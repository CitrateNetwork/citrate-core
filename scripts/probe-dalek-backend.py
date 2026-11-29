#!/usr/bin/env python3
"""RUSTSEC-2026-0620 semantic probe: build curve25519-dalek 4.x as this job would, and look.

check-dalek-avx512.py reads the build files for settings that could compile the AVX-512 (IFMA)
backend of curve25519-dalek 4.x. This probe does not depend on reading them: it builds every
curve25519-dalek below 5.1.0 in Cargo.lock with the repo's own toolchain, .cargo config and
the job's environment (RUSTFLAGS and friends are inherited, not set), then fails if

- the build script emitted `cargo:rustc-cfg=nightly` (a nightly compiler), or
- the compiled rlib holds any AVX-512 IFMA backend symbol (backend::vector::ifma, or a
  spec_avx512ifma_avx512vl function), whatever put it there (a nightly compiler, or
  RUSTC_BOOTSTRAP with a forced --cfg nightly, which the build script does not see), or
- the rlib or the build script output cannot be found, or `nm` cannot read it (fail closed).

Measured 2026-11-29 on citrate-core-linux-build (stable 1.98.1, x86_64): the default release
build of 4.1.3 has 0 IFMA symbols; with RUSTC_BOOTSTRAP=1 and RUSTFLAGS=--cfg=nightly it has
44 (and the build script still emits no nightly cfg, which is why the symbols are checked).
The backend exists only on x86_64; on another architecture the probe says so and passes.

--self-test builds the same crate with RUSTC_BOOTSTRAP=1 and RUSTFLAGS=--cfg=nightly and fails
unless the probe detects the backend.

Usage: probe-dalek-backend.py [--self-test] [--lock Cargo.lock] [--target-dir DIR]
"""
import argparse
import json
import os
import platform
import re
import subprocess
import sys
from pathlib import Path

ADVISORY = "RUSTSEC-2026-0620"
FIXED = (5, 1, 0)
IFMA = re.compile(r"backend::vector::ifma|spec_avx512ifma|avx512ifma", re.IGNORECASE)


def vtuple(v: str) -> tuple[int, ...]:
    return tuple(int(p) for p in v.split("-")[0].split("+")[0].split(".")[:3])


def old_versions(lock_path: Path) -> list[str]:
    # Cargo.lock writes each package as name = "..." then version = "..."; no TOML parser needed.
    text = lock_path.read_text(encoding="utf-8")
    found = re.findall(r'^name = "curve25519-dalek"\nversion = "([^"]+)"$', text, re.MULTILINE)
    return sorted({v for v in found if vtuple(v) < FIXED})


def probe(version: str, target_dir: Path, env: dict) -> list[str]:
    """Build curve25519-dalek@version and return the findings (empty = backend not compiled)."""
    cmd = ["cargo", "build", "--locked", "--release", "-p", f"curve25519-dalek@{version}", "--message-format=json"]
    r = subprocess.run(cmd, env={**env, "CARGO_TARGET_DIR": str(target_dir)}, capture_output=True, text=True)
    if r.returncode != 0:
        return [f"curve25519-dalek {version}: the probe build failed:\n{r.stderr[-2000:]}"]
    rlib = out_dir = None
    for line in r.stdout.splitlines():
        try:
            m = json.loads(line)
        except ValueError:
            continue
        if f"curve25519-dalek@{version}" not in m.get("package_id", "") and f"curve25519-dalek#{version}" not in m.get("package_id", ""):
            continue
        if m.get("reason") == "compiler-artifact" and m.get("target", {}).get("name") == "curve25519_dalek":
            rlib = next((f for f in m.get("filenames", []) if f.endswith(".rlib")), rlib)
        if m.get("reason") == "build-script-executed":
            out_dir = m.get("out_dir")
    findings = []
    if out_dir is None:
        findings.append(f"curve25519-dalek {version}: no build script output found (fail closed)")
    else:
        output = Path(out_dir).parent / "output"
        try:
            if re.search(r"^cargo::?rustc-cfg=nightly$", output.read_text(), re.MULTILINE):
                findings.append(f"curve25519-dalek {version}: its build script set cfg(nightly) (a nightly compiler)")
        except OSError as e:
            findings.append(f"curve25519-dalek {version}: cannot read {output}: {e} (fail closed)")
    if rlib is None:
        findings.append(f"curve25519-dalek {version}: no rlib in the build output (fail closed)")
        return findings
    nm = subprocess.run(["nm", "-C", rlib], capture_output=True, text=True)
    if nm.returncode != 0 or not nm.stdout.strip():
        findings.append(f"curve25519-dalek {version}: nm could not read {rlib} (fail closed): {nm.stderr[-500:]}")
        return findings
    hits = sorted({l.split()[-1] for l in nm.stdout.splitlines() if IFMA.search(l)})
    if hits:
        findings.append(f"curve25519-dalek {version}: {len(hits)} AVX-512 IFMA backend symbol(s) compiled in, e.g. {hits[0]}")
    return findings


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--self-test", action="store_true")
    ap.add_argument("--lock", default="Cargo.lock")
    ap.add_argument("--target-dir", default="target/dalek-probe")
    args = ap.parse_args()
    if platform.machine() not in ("x86_64", "AMD64"):
        print(f"{ADVISORY} probe: {platform.machine()} has no AVX-512 backend in curve25519-dalek; nothing to probe")
        return
    versions = old_versions(Path(args.lock))
    if not versions:
        print(f"{ADVISORY} probe: no curve25519-dalek below 5.1.0 in {args.lock}: the acceptance is stale, remove it")
        sys.exit(1)
    target = Path(args.target_dir)
    if args.self_test:
        env = {**os.environ, "RUSTC_BOOTSTRAP": "1", "RUSTFLAGS": (os.environ.get("RUSTFLAGS", "") + " --cfg=nightly").strip()}
        missed = [v for v in versions if not any("IFMA" in f for f in probe(v, target / "self-test", env))]
        if missed:
            print(f"{ADVISORY} probe self-test FAILED: the forced backend was not detected for {', '.join(missed)}")
            sys.exit(1)
        print(f"{ADVISORY} probe self-test: the forced AVX-512 backend is detected ({', '.join(versions)})")
        return
    findings = [f for v in versions for f in probe(v, target / "job", dict(os.environ))]
    if findings:
        print(f"{ADVISORY} probe failed:", *findings, sep="\n  ")
        sys.exit(1)
    print(f"{ADVISORY} probe: curve25519-dalek {', '.join(versions)} built with this job's toolchain, config and "
          f"environment has no AVX-512 IFMA backend and no nightly cfg")


if __name__ == "__main__":
    main()
