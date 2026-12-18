#!/usr/bin/env python3
# created: 2026-12-18 | branch: feat/063-docs-screenshots-e2e | author: Larry Klosowski (Claude Opus 5.5, SHOTS lane)
# status: active
"""Tests for profile_path.py (the guard on --save-profile / --profile). Standard library only:

    python3 -I e2e/screenshots/lib/test_profile_path.py

Runs in a temporary folder that stands in for /root; touches nothing else.
"""
import os
import sys
import tempfile
import unittest

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import profile_path as pp  # noqa: E402


class Guard(unittest.TestCase):
    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.root = os.path.realpath(self.tmp.name)

    def tearDown(self):
        self.tmp.cleanup()

    def why(self, path, must_exist=False):
        return pp.refuse_reason(path, must_exist, prefix_dir=self.root)

    def test_the_real_prefix_is_root(self):
        self.assertEqual(pp.PREFIX_DIR, "/root")
        self.assertEqual(pp.PREFIX_NAME, "citrate-shots-profile")
        p = "/root/citrate-shots-profile-unit-test-that-does-not-exist"
        if not os.path.lexists(p):
            self.assertIsNone(pp.refuse_reason(p, False))

    def test_dangerous_paths_are_refused(self):
        for p in ["/", "/run", "/home", "/root", "/etc", "/usr/bin", "", "relative/citrate-shots-profile",
                  "/root/citrate-shots-profile/..", "/root/../root/citrate-shots-profile", "/root//citrate-shots-profile",
                  "/root/other", "/root/citrate-shots-profile/sub", "/tmp/citrate-shots-profile",
                  "/root/citrate-shots-profile x", "/root/citrate-shots-profile;rm"]:
            self.assertIsNotNone(pp.refuse_reason(p, False), p)

    def test_new_folder_under_prefix_is_allowed_for_save_only(self):
        p = os.path.join(self.root, "citrate-shots-profile")
        self.assertIsNone(self.why(p))
        self.assertIn("does not exist", self.why(p, must_exist=True))
        self.assertIsNone(self.why(p + "-qa2"))

    def test_existing_folder_without_marker_is_refused(self):
        p = os.path.join(self.root, "citrate-shots-profile")
        os.mkdir(p)
        self.assertIn("not made by --sign-in", self.why(p))
        self.assertIn("not made by --sign-in", self.why(p, must_exist=True))

    def test_existing_folder_with_marker_is_allowed(self):
        p = os.path.join(self.root, "citrate-shots-profile")
        os.mkdir(p)
        open(os.path.join(p, pp.MARKER), "w").close()
        self.assertIsNone(self.why(p))
        self.assertIsNone(self.why(p, must_exist=True))

    def test_symlinks_are_refused(self):
        target = os.path.join(self.root, "elsewhere")
        os.mkdir(target)
        open(os.path.join(target, pp.MARKER), "w").close()
        link = os.path.join(self.root, "citrate-shots-profile")
        os.symlink(target, link)
        self.assertIn("symlink", self.why(link))

    def test_marker_must_be_a_file_and_home_a_folder(self):
        p = os.path.join(self.root, "citrate-shots-profile")
        os.mkdir(p)
        os.mkdir(os.path.join(p, pp.MARKER))
        self.assertIn("plain file", self.why(p))
        os.rmdir(os.path.join(p, pp.MARKER))
        open(os.path.join(p, pp.MARKER), "w").close()
        os.symlink("/", os.path.join(p, "home"))
        self.assertIn("not a plain folder", self.why(p))

    def test_a_file_is_refused(self):
        p = os.path.join(self.root, "citrate-shots-profile")
        open(p, "w").close()
        self.assertIn("not a folder", self.why(p))

    def test_cli(self):
        self.assertEqual(pp.main(["check-save", "/"]), 2)
        self.assertEqual(pp.main(["check-use", "/run"]), 2)
        self.assertEqual(pp.main(["nope", "/root/citrate-shots-profile"]), 2)


if __name__ == "__main__":
    unittest.main()
