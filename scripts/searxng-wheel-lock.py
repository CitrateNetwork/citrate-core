#!/usr/bin/env python3
"""Generate the SearXNG wheel locks that Citrate Core installs from (0.6.4, WP SEARCH-064).

    python3 -I scripts/searxng-wheel-lock.py --work <empty dir> [--platform <p> ...] [--write]

Core installs SearXNG on the member's own computer from upstream parts only: the pinned
python-build-standalone runtime (components/toolchain-bundle.json, `python`), the pinned SearXNG
source archive (the bundle's `searxng` `upstream`), and the wheels named in
components/locks/searxng-<version>-<platform>-cp312.json, each fetched from files.pythonhosted.org
by exact URL and checked against its SHA-256 before use. Nothing is rebuilt or re-hosted by
Citrate. This script writes those lock files.

For each platform it:
  1. resolves the dependency closure of SearXNG's own requirements.txt (read from the pinned,
     hash-checked source archive) for that platform and CPython 3.12 with `uv pip compile
     --python-platform` (pip's --platform does not evaluate environment markers for the target,
     so Windows-only dependencies would be missed), constrained to the versions already proven
     on macOS arm64 on 2026-10-04 (components/locks/searxng-constraints.txt);
  2. downloads exactly those versions as binary wheels for the platform tags with
     `pip download --no-deps --only-binary=:all: --platform ...`;
  3. hashes every wheel and checks it against the SHA-256 PyPI publishes for that file
     (https://pypi.org/pypi/<name>/<version>/json), taking the file's URL from the same answer.

A wheel whose local hash differs from PyPI's digest stops the run. Needs network access to
pypi.org, files.pythonhosted.org, github.com and api.github.com, `uv` on PATH, and Python 3.9+.
It never installs anything into this interpreter and never runs downloaded code.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import subprocess
import sys
import tarfile
import urllib.request

REPO = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
BUNDLE = os.path.join(REPO, "components", "toolchain-bundle.json")
LOCKS = os.path.join(REPO, "components", "locks")
CONSTRAINTS = os.path.join(LOCKS, "searxng-constraints.txt")

# The python-build-standalone target of each Core platform, the uv platform used for marker
# evaluation, and the wheel tags pip may pick (pip expands each to the older compatible tags).
PLATFORMS = {
    "macos-arm64": {"uv": "aarch64-apple-darwin", "tags": ["macosx_11_0_arm64"]},
    "linux-x64": {"uv": "x86_64-manylinux_2_17", "tags": ["manylinux_2_17_x86_64"]},
    "linux-arm64": {"uv": "aarch64-manylinux_2_17", "tags": ["manylinux_2_17_aarch64"]},
    "windows-x64": {"uv": "x86_64-pc-windows-msvc", "tags": ["win_amd64"]},
}
# Needed only to install the SearXNG source archive with --no-build-isolation; not run by SearXNG.
BUILD_ONLY = ["packaging", "setuptools", "wheel"]


def die(msg: str) -> None:
    print(f"searxng-wheel-lock: {msg}", file=sys.stderr)
    sys.exit(1)


def sha256_file(path: str) -> str:
    h = hashlib.sha256()
    with open(path, "rb") as f:
        for chunk in iter(lambda: f.read(1 << 20), b""):
            h.update(chunk)
    return h.hexdigest()


def fetch(url: str, dest: str) -> None:
    if not url.startswith("https://"):
        die(f"refusing a non-https url {url}")
    req = urllib.request.Request(url, headers={"User-Agent": "citrate-core-lock-generator"})
    with urllib.request.urlopen(req, timeout=120) as r, open(dest + ".part", "wb") as out:
        while True:
            b = r.read(1 << 20)
            if not b:
                break
            out.write(b)
    os.replace(dest + ".part", dest)


def norm(name: str) -> str:
    return re.sub(r"[-_.]+", "-", name).lower()


def read_pins(path: str) -> dict[str, str]:
    pins = {}
    for line in open(path):
        line = line.split("#", 1)[0].strip()
        if not line:
            continue
        name, _, ver = line.partition("==")
        if not ver:
            die(f"{path}: not an exact pin: {line!r}")
        pins[norm(name)] = ver.split()[0]
    return pins


def pypi_file(name: str, version: str, filename: str) -> dict:
    url = f"https://pypi.org/pypi/{name}/{version}/json"
    req = urllib.request.Request(url, headers={"User-Agent": "citrate-core-lock-generator"})
    with urllib.request.urlopen(req, timeout=60) as r:
        meta = json.load(r)
    for f in meta.get("urls", []):
        if f.get("filename") == filename:
            return f
    die(f"PyPI lists no file {filename} for {name} {version}")
    return {}


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--work", required=True)
    ap.add_argument("--platform", action="append", choices=sorted(PLATFORMS))
    ap.add_argument("--write", action="store_true", help="write the lock files into components/locks")
    args = ap.parse_args()
    plats = args.platform or list(PLATFORMS)
    work = os.path.abspath(args.work)
    os.makedirs(work, exist_ok=True)

    bundle = json.load(open(BUNDLE))
    tools = {t["name"]: t for t in bundle["tools"]}
    sx, py = tools["searxng"], tools["python"]
    up = sx["upstream"]
    src = os.path.join(work, "searxng-src.tar.gz")
    if not (os.path.exists(src) and sha256_file(src) == up["sha256"]):
        fetch(up["url"], src)
    got = sha256_file(src)
    if got != up["sha256"]:
        die(f"the SearXNG archive hashes to {got}, the bundle pins {up['sha256']}")
    print(f"searxng-wheel-lock: SearXNG source {up['sha256']} ok")
    with tarfile.open(src) as t:
        m = next(
            (m for m in t.getmembers() if m.isfile() and m.name.count("/") == 1 and m.name.endswith("/requirements.txt")),
            None,
        )
        if m is None:
            die("no top-level requirements.txt in the SearXNG archive")
        reqs = t.extractfile(m).read().decode()
    req_path = os.path.join(work, "requirements.txt")
    with open(req_path, "w") as f:
        f.write(reqs)
        f.write("".join(f"{b}\n" for b in BUILD_ONLY))
    constraints = read_pins(CONSTRAINTS)

    for plat in plats:
        spec = PLATFORMS[plat]
        out = subprocess.run(
            ["uv", "pip", "compile", req_path, "-c", CONSTRAINTS, "--python-platform", spec["uv"],
             "--python-version", "3.12", "--only-binary", ":all:", "--no-header", "--no-annotate",
             "--no-strip-markers", "--index-url", "https://pypi.org/simple"],
            check=True, capture_output=True, text=True,
        ).stdout
        closure = {}
        for line in out.splitlines():
            line = line.split("#", 1)[0].strip()
            if not line:
                continue
            pin = line.split(";", 1)[0].strip()
            name, _, ver = pin.partition("==")
            closure[norm(name)] = (name.strip(), ver.strip())
        new = sorted(n for n in closure if n not in constraints)
        changed = sorted(n for n in closure if n in constraints and constraints[n] != closure[n][1])
        if changed:
            die(f"{plat}: versions differ from the proven set: {changed}")
        wheel_dir = os.path.join(work, "wheels", plat)
        os.makedirs(wheel_dir, exist_ok=True)
        cmd = [sys.executable, "-I", "-m", "pip", "download", "--quiet", "--disable-pip-version-check",
               "--no-deps", "--only-binary=:all:", "--python-version", "3.12", "--implementation", "cp",
               "--index-url", "https://pypi.org/simple", "-d", wheel_dir]
        for tag in spec["tags"]:
            cmd += ["--platform", tag]
        cmd += [f"{n}=={v}" for n, v in closure.values()]
        subprocess.run(cmd, check=True, env={**os.environ, "PIP_CONFIG_FILE": os.devnull})
        files = sorted(os.listdir(wheel_dir))
        wheels = []
        for key, (name, ver) in sorted(closure.items()):
            stem = norm(name).replace("-", "_")
            matches = [f for f in files if f.endswith(".whl") and norm(f.split("-")[0]).replace("-", "_") == stem
                       and f.split("-")[1] == ver]
            if len(matches) != 1:
                die(f"{plat}: expected one wheel for {name} {ver}, found {matches}")
            fn = matches[0]
            path = os.path.join(wheel_dir, fn)
            digest = sha256_file(path)
            meta = pypi_file(name, ver, fn)
            if meta.get("digests", {}).get("sha256") != digest:
                die(f"{plat}: {fn} hashes to {digest}, PyPI publishes {meta.get('digests')}")
            if not str(meta.get("url", "")).startswith("https://files.pythonhosted.org/"):
                die(f"{plat}: {fn} is not served from files.pythonhosted.org")
            wheels.append({
                "name": name,
                "version": ver,
                "filename": fn,
                "url": meta["url"],
                "sha256": digest,
                "size": os.path.getsize(path),
                "build_only": key in BUILD_ONLY,
            })
        lock = {
            "schema": 1,
            "component": "searxng",
            "searxng": sx["version"],
            "python": py["version"],
            "platform": plat,
            "wheel_tags": spec["tags"],
            "generated_by": "scripts/searxng-wheel-lock.py",
            "note": (
                "Every wheel is fetched from files.pythonhosted.org by this exact URL and checked against "
                "this SHA-256 (the digest PyPI publishes for the file) before pip installs it with "
                "--no-index --require-hashes --only-binary=:all:. Versions are the set proven on macOS arm64 "
                "on 2026-10-04" + (f"; added for this platform: {', '.join(new)}" if new else "") + "."
            ),
            "wheels": wheels,
        }
        text = json.dumps(lock, indent=2) + "\n"
        name = f"searxng-{sx['version'].split('+')[0]}-{plat}-cp312.json"
        dest = os.path.join(LOCKS if args.write else work, name)
        with open(dest, "w") as f:
            f.write(text)
        size = sum(w["size"] for w in wheels)
        print(f"searxng-wheel-lock: {plat}: {len(wheels)} wheels, {size} bytes, new {new or 'none'} -> {dest}")


if __name__ == "__main__":
    main()
