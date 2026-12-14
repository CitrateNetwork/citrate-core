#!/usr/bin/env python3
"""Keep the RUSTSEC-2025-0055 audit ignore honest (tracing-subscriber < 0.3.20).

The advisory: tracing-subscriber's fmt formatters wrote logged values without
escaping ANSI sequences, so logging attacker-controlled input could poison a
terminal or log viewer. Fixed in 0.3.20; there is no fixed 0.2.x. The audit
step ignores it, and this check fails CI when the reason for that ignore stops
being true:

1. a crate other than ark-relations 0.4.x depends on a tracing-subscriber
   below 0.3.20 (the ignore does not cover a new user);
2. no tracing-subscriber below 0.3.20 is left in Cargo.lock (the ignore is
   stale: delete it, and this check with it);
3. today is after EXPIRES (decide again; do not renew by reflex).

Verified 2026-12-07 against Cargo.lock at main 2f9df1c6 and the ark-relations
0.4.0 source:

- Cargo.lock holds one tracing-subscriber, 0.2.25. Its only user is
  ark-relations 0.4.0, reached by ark-crypto-primitives 0.4.0 and ark-snark
  0.4.0 from citrate-commd (citrate-chain at the pinned rev). citrate-commd
  asks for ark-crypto-primitives with `features = ["sponge"]` and the
  default features on; the default `std` feature turns on ark-relations/std,
  which is what pulls tracing-subscriber 0.2. So it is compiled on every
  target (`cargo tree -i tracing-subscriber@0.2.25` shows it for Linux,
  Windows and macOS), even though commd only hashes (Poseidon sponge).
- Not reachable in practice: ark-relations uses tracing-subscriber only for
  its ConstraintLayer (src/r1cs/trace.rs), a tracing Layer that records
  constraint-system spans for debugging. It takes effect only when a program
  installs that layer in its subscriber; neither citrate-core nor
  citrate-commd does (no ConstraintLayer anywhere in either repo). Core's
  own logging does not use tracing-subscriber.
- Fix: ark-relations 0.6 takes tracing-subscriber ^0.3, but that is the ark
  0.6 line (a semver-major move for every ark crate commd uses). The cheaper
  fix is in citrate-commd: ark-crypto-primitives with default-features =
  false and features = ["sponge"] should drop ark-relations/std and with it
  tracing-subscriber. commd is a consensus source in citrate-chain (class C),
  so that change belongs to the chain lane; core takes it with the next commd
  re-pin, and this check then reports the ignore as stale.

Usage: check-tracing-subscriber-users.py [--lock Cargo.lock] [--self-test]
"""
import argparse
import sys
import tomllib
from datetime import date, timedelta

ADVISORY = "RUSTSEC-2025-0055"
EXPIRES = date(2027, 1, 31)
FIXED = (0, 3, 20)
ALLOWED_USER = "ark-relations"
ALLOWED_USER_LINE = (0, 4)


def vtuple(v: str) -> tuple[int, ...]:
    return tuple(int(p) for p in v.split("-")[0].split("+")[0].split(".")[:3])


def check(lock: dict, today: date) -> list[str]:
    """Return the failures for one parsed Cargo.lock (empty list = pass)."""
    pkgs = lock.get("package", [])
    versions = [p["version"] for p in pkgs if p.get("name") == "tracing-subscriber"]
    old = {v for v in versions if vtuple(v) < FIXED}
    errors = []
    if today > EXPIRES:
        errors.append(f"the {ADVISORY} ignore expired on {EXPIRES}: decide again")
    if not old:
        errors.append(
            f"no tracing-subscriber below {'.'.join(map(str, FIXED))} in Cargo.lock: "
            f"the {ADVISORY} ignore is stale, remove it and this check"
        )
        return errors
    for p in pkgs:
        for dep in p.get("dependencies", []):
            parts = dep.split()
            if parts[0] != "tracing-subscriber":
                continue
            # A bare name means the lock holds exactly one tracing-subscriber.
            dv = parts[1] if len(parts) > 1 else (versions[0] if len(versions) == 1 else None)
            if dv is not None and dv not in old:
                continue
            ok = p["name"] == ALLOWED_USER and vtuple(p["version"])[:2] == ALLOWED_USER_LINE
            if not ok:
                errors.append(
                    f"{p['name']} {p['version']} -> tracing-subscriber {dv or '?'}: "
                    f"not covered by the {ADVISORY} ignore"
                )
    return errors


def _lock(*pkgs: tuple[str, str, list[str]]) -> dict:
    return {"package": [{"name": n, "version": v, "dependencies": d} for n, v, d in pkgs]}


def self_test() -> None:
    # Dates derive from EXPIRES, so renewing the window keeps the expiry cases meaningful.
    ok_day = EXPIRES - timedelta(days=30)
    base = [("tracing-subscriber", "0.2.25", []), ("ark-relations", "0.4.0", ["tracing-subscriber"])]
    cases = [
        ("allowed user only", _lock(*base), ok_day, 0),
        ("last day of the window", _lock(*base), EXPIRES, 0),
        ("expired", _lock(*base), EXPIRES + timedelta(days=1), 1),
        ("new direct user", _lock(*base, ("tracing-appender", "0.1.2", ["tracing-subscriber"])), ok_day, 1),
        ("ark-relations 0.5 on the old line",
         _lock(("tracing-subscriber", "0.2.25", []), ("ark-relations", "0.5.1", ["tracing-subscriber"])), ok_day, 1),
        ("stale: only a fixed tracing-subscriber",
         _lock(("tracing-subscriber", "0.3.20", []), ("ark-relations", "0.6.0", ["tracing-subscriber"])), ok_day, 1),
        ("stale: none at all", _lock(("ark-relations", "0.4.0", [])), ok_day, 1),
        ("two versions, new user on the fixed one",
         _lock(("tracing-subscriber", "0.2.25", []), ("tracing-subscriber", "0.3.22", []),
               ("ark-relations", "0.4.0", ["tracing-subscriber 0.2.25"]),
               ("citrate-core", "0.6.0", ["tracing-subscriber 0.3.22"])), ok_day, 0),
        ("two versions, new user on the old one",
         _lock(("tracing-subscriber", "0.2.25", []), ("tracing-subscriber", "0.3.22", []),
               ("ark-relations", "0.4.0", ["tracing-subscriber 0.2.25"]),
               ("citrate-core", "0.6.0", ["tracing-subscriber 0.2.25"])), ok_day, 1),
    ]
    bad = []
    for name, lock, day, want in cases:
        got = len(check(lock, day))
        if got != want:
            bad.append(f"{name}: expected {want} failure(s), got {got}")
    if bad:
        print("self-test FAILED:", *bad, sep="\n  ")
        sys.exit(1)
    print(f"self-test: {len(cases)} cases pass")


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--lock", default="Cargo.lock")
    ap.add_argument("--self-test", action="store_true")
    args = ap.parse_args()
    if args.self_test:
        self_test()
        return
    with open(args.lock, "rb") as f:
        lock = tomllib.load(f)
    errors = check(lock, date.today())
    if errors:
        print(f"{ADVISORY} ignore check failed:", *errors, sep="\n  ")
        sys.exit(1)
    print(f"{ADVISORY}: tracing-subscriber < 0.3.20 only via {ALLOWED_USER} 0.4; ignore expires {EXPIRES}")


if __name__ == "__main__":
    main()
