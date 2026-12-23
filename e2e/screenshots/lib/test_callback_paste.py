#!/usr/bin/env python3
# created: 2026-12-22 | branch: feat/v60-l0-wp37b-signin-netns | author: Larry Klosowski (Claude Opus 5.5, SHOTS-066 lane)
# status: active
"""Tests for callback_paste.py (the pasted sign-in callback). Standard library only:

    python3 -I e2e/screenshots/lib/test_callback_paste.py

The delivery tests start a one-shot listener on 127.0.0.1 (a free port) that stands in for the
app's; nothing else is touched.
"""
import http.server
import os
import sys
import threading
import unittest
from urllib.parse import parse_qs, urlencode, urlsplit

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import callback_paste as cp  # noqa: E402

STATE = "st4te-Abc_123"
CODE = "c0de-SECRET-value"
OPENED = "https://auth.citrate.ai/authorize?" + urlencode({
    "response_type": "code", "client_id": "citrate-core",
    "redirect_uri": "http://127.0.0.1:43123/auth/callback", "state": STATE, "nonce": "n",
})


def good(**over):
    q = {"code": CODE, "state": STATE}
    q.update(over)
    return "http://127.0.0.1:43123/auth/callback?" + urlencode(q)


class Expected(unittest.TestCase):
    def test_reads_port_path_state_from_the_opened_address(self):
        self.assertEqual(cp.expected_from_opened(OPENED), (43123, "/auth/callback", STATE))

    def test_refuses_an_opened_address_without_state(self):
        with self.assertRaises(cp.Refused):
            cp.expected_from_opened(OPENED.replace("state=", "x="))

    def test_refuses_a_redirect_uri_off_loopback(self):
        with self.assertRaises(cp.Refused):
            cp.expected_from_opened(OPENED.replace("127.0.0.1", "example.com"))


class Check(unittest.TestCase):
    def ok(self, pasted):
        return cp.check(pasted, 43123, "/auth/callback", STATE)

    def refused(self, pasted):
        with self.assertRaises(cp.Refused) as e:
            self.ok(pasted)
        msg = str(e.exception)
        # A refusal never repeats the code (or the pasted text) back.
        self.assertNotIn(CODE, msg)
        self.assertNotIn("c0de", msg)
        return msg

    def test_accepts_the_real_shape_and_sends_only_code_and_state(self):
        t = self.ok("  " + good(iss="https://auth.citrate.ai", extra="x") + "\n")
        u = urlsplit(t)
        self.assertEqual(u.path, "/auth/callback")
        self.assertEqual(parse_qs(u.query), {"code": [CODE], "state": [STATE]})

    def test_refuses_https(self):
        self.refused(good().replace("http://", "https://"))

    def test_refuses_another_host(self):
        self.refused(good().replace("127.0.0.1", "localhost"))
        self.refused(good().replace("127.0.0.1", "10.0.2.2"))

    def test_refuses_another_port(self):
        self.refused(good().replace(":43123", ":43124"))
        self.refused(good().replace(":43123", ""))

    def test_refuses_another_path(self):
        self.refused(good().replace("/auth/callback", "/auth/callback/../x"))
        self.refused(good().replace("/auth/callback", "/callback"))

    def test_refuses_user_and_fragment(self):
        self.refused(good().replace("http://", "http://u:p@"))
        self.refused(good() + "#frag")

    def test_refuses_a_state_from_another_sign_in(self):
        self.assertIn("state", self.refused(good(state="other")))

    def test_refuses_missing_or_doubled_code_and_state(self):
        self.refused("http://127.0.0.1:43123/auth/callback?state=" + STATE)
        self.refused("http://127.0.0.1:43123/auth/callback?code=" + CODE)
        self.refused(good() + "&code=second")
        self.refused(good() + "&state=" + STATE)
        self.refused("http://127.0.0.1:43123/auth/callback?code=&state=" + STATE)

    def test_refuses_an_error_callback(self):
        self.refused("http://127.0.0.1:43123/auth/callback?error=access_denied&state=" + STATE)

    def test_refuses_spaces_controls_and_shell_text(self):
        self.refused(good() + " ; rm -rf /")
        self.refused(good().replace("code=", "co\x1bde="))
        self.refused("$(id)")
        self.refused("")
        self.refused("http://127.0.0.1:43123/auth/callback?" + "a" * cp.MAX_LEN)

    def test_refuses_a_bad_port_number(self):
        self.refused("http://127.0.0.1:99999/auth/callback?code=a&state=" + STATE)


class Deliver(unittest.TestCase):
    def serve_once(self, status=200):
        seen = []

        class H(http.server.BaseHTTPRequestHandler):
            def do_GET(self):  # noqa: N802
                seen.append(self.path)
                self.send_response(status)
                self.end_headers()
                self.wfile.write(b"ok")

            def log_message(self, *a):
                pass

        srv = http.server.HTTPServer(("127.0.0.1", 0), H)
        th = threading.Thread(target=srv.handle_request, daemon=True)
        th.start()
        return srv, th, seen

    def test_one_get_with_the_checked_target(self):
        srv, th, seen = self.serve_once()
        port = srv.server_address[1]
        target = cp.check(good().replace("43123", str(port)), port, "/auth/callback", STATE)
        ok, note = cp.deliver(port, target, timeout=5)
        th.join(5)
        srv.server_close()
        self.assertTrue(ok)
        self.assertEqual(seen, [target])
        self.assertNotIn(CODE, note)

    def test_an_error_status_is_not_ok_and_holds_no_secret(self):
        srv, th, seen = self.serve_once(400)
        port = srv.server_address[1]
        ok, note = cp.deliver(port, "/auth/callback?code=" + CODE + "&state=s", timeout=5)
        th.join(5)
        srv.server_close()
        self.assertFalse(ok)
        self.assertIn("400", note)
        self.assertNotIn(CODE, note)

    def test_nothing_listening_is_not_ok_and_holds_no_secret(self):
        srv = http.server.HTTPServer(("127.0.0.1", 0), http.server.BaseHTTPRequestHandler)
        port = srv.server_address[1]
        srv.server_close()
        ok, note = cp.deliver(port, "/auth/callback?code=" + CODE + "&state=s", timeout=5)
        self.assertFalse(ok)
        self.assertNotIn(CODE, note)


if __name__ == "__main__":
    unittest.main(verbosity=1)
