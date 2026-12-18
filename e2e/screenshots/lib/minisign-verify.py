#!/usr/bin/env python3
# created: 2026-12-18 | branch: feat/063-docs-screenshots-e2e | author: Larry Klosowski (Claude Opus 5.5, SHOTS lane)
# status: active
"""A minisign verifier for hosts with no minisign package (Ubuntu 22.04 has none).

Implements only what fetch-feed-release.sh calls: `minisign -Vq -p PUB -m FILE -x SIG`.
Verifies the signature (Ed25519; prehashed BLAKE2b-512 for "ED") and the global signature over the
trusted comment, and checks the key id. Exit 0 when both verify, 1 otherwise. Uses `cryptography`.
"""
import base64
import hashlib
import sys

from cryptography.exceptions import InvalidSignature
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PublicKey


def b64line(path, index):
    lines = [l.rstrip("\r\n") for l in open(path, encoding="utf-8")]
    return lines, base64.b64decode(lines[index])


def main(argv):
    pub = msg = sig = None
    i = 0
    while i < len(argv):
        a = argv[i]
        if a in ("-V", "-Vq", "-q"):
            i += 1
            continue
        if a in ("-p", "-m", "-x") and i + 1 < len(argv):
            if a == "-p":
                pub = argv[i + 1]
            elif a == "-m":
                msg = argv[i + 1]
            else:
                sig = argv[i + 1]
            i += 2
            continue
        print(f"minisign-verify: unsupported argument {a}", file=sys.stderr)
        return 2
    if not (pub and msg and sig):
        print("usage: minisign -Vq -p PUB -m FILE -x SIG", file=sys.stderr)
        return 2
    _, pk = b64line(pub, 1)
    lines, s = b64line(sig, 1)
    if len(pk) != 42 or pk[:2] != b"Ed" or len(s) != 74:
        print("minisign-verify: malformed key or signature", file=sys.stderr)
        return 1
    if pk[2:10] != s[2:10]:
        print("minisign-verify: signature made with another key", file=sys.stderr)
        return 1
    key = Ed25519PublicKey.from_public_bytes(pk[10:])
    data = open(msg, "rb").read()
    if s[:2] == b"ED":
        data = hashlib.blake2b(data, digest_size=64).digest()
    elif s[:2] != b"Ed":
        print("minisign-verify: unknown signature algorithm", file=sys.stderr)
        return 1
    trusted = lines[2]
    if not trusted.startswith("trusted comment: "):
        print("minisign-verify: no trusted comment", file=sys.stderr)
        return 1
    try:
        key.verify(s[10:], data)
        key.verify(base64.b64decode(lines[3]), s[10:] + trusted[len("trusted comment: "):].encode())
    except InvalidSignature:
        print("minisign-verify: signature verification failed", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
