#!/usr/bin/env python3
# created: 2026-12-18 | branch: feat/063-docs-screenshots-e2e | author: Larry Klosowski (Claude Opus 5.5, SHOTS lane)
# status: active
"""The only folders a saved QA profile may live in, checked before anything is written there.

    profile_path.py check-save PATH   a folder --sign-in may save into (new, or one it saved before)
    profile_path.py check-use PATH    a folder --profile may read (one --sign-in saved)

Exit 0 and print nothing when PATH is allowed; exit 2 with the reason otherwise. sign-in.py and
run-local.sh both call it, so a slip such as `--save-profile /` or `/run` is refused before the app
starts and before any chmod or delete.

Allowed: an absolute, normalised path whose parent is PREFIX_DIR (/root) and whose name starts with
PREFIX_NAME (citrate-shots-profile), that is not a symlink. When it exists it must be a real folder
holding the MARKER file this tool writes on a save; a folder without the marker is someone else's.
"""
import os
import stat
import sys

PREFIX_DIR = "/root"
PREFIX_NAME = "citrate-shots-profile"
MARKER = ".citrate-shots-profile"
NAME_CHARS = set("abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ0123456789._-")


def refuse_reason(path, must_exist, prefix_dir=PREFIX_DIR, prefix_name=PREFIX_NAME):
    """None when the path is allowed, else why not."""
    if not path or not os.path.isabs(path):
        return f"'{path}' is not an absolute path"
    if os.path.normpath(path) != path or "//" in path:
        return f"'{path}' is not a normalised path"
    parent, name = os.path.split(path)
    if parent != prefix_dir or not name.startswith(prefix_name) or not set(name) <= NAME_CHARS:
        return f"'{path}' is not {prefix_dir}/{prefix_name}* (the only place a QA profile may live)"
    try:
        st = os.lstat(path)
    except FileNotFoundError:
        if must_exist:
            return f"'{path}' does not exist (make it with --sign-in --save-profile)"
        return None
    if stat.S_ISLNK(st.st_mode):
        return f"'{path}' is a symlink"
    if not stat.S_ISDIR(st.st_mode):
        return f"'{path}' is not a folder"
    m = os.path.join(path, MARKER)
    try:
        mst = os.lstat(m)
    except FileNotFoundError:
        return f"'{path}' exists but was not made by --sign-in (no {MARKER} in it)"
    if not stat.S_ISREG(mst.st_mode):
        return f"'{m}' is not a plain file"
    home = os.path.join(path, "home")
    if os.path.lexists(home) and (os.path.islink(home) or not os.path.isdir(home)):
        return f"'{home}' is not a plain folder"
    return None


def main(argv):
    if len(argv) != 2 or argv[0] not in ("check-save", "check-use"):
        print("usage: profile_path.py check-save|check-use PATH", file=sys.stderr)
        return 2
    why = refuse_reason(argv[1], must_exist=argv[0] == "check-use")
    if why:
        print(f"refused: {why}", file=sys.stderr)
        return 2
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
