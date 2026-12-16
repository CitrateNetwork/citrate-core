#!/usr/bin/env bash
# created: 2026-12-14 | branch: fix/062-acp-local-route-turn | author: Larry Klosowski (Claude Fable 5.2, ACP-LOCALFIX lane)
# status: active
#
# swap-app-binary.sh — write a copy of a Citrate Core .deb whose app executable (usr/bin/citrate-core)
# is a build of this checkout, so packaged acceptance can judge an app change before a release
# carries it. Every sidecar, agent and resource stays the release's own bytes; only the app
# executable differs. It is the proof a change to the app's Rust or page gets between "the unit
# tests pass" and "a release build passes": the installed package, the bundled agents, and this
# checkout's app.
#
# The app executable to put in is a release build of this checkout with the page compiled in:
#   npm ci && node_modules/.bin/tauri build --no-bundle -- --locked
# which leaves it at target/release/citrate-core.
#
# Usage: scripts/ci/linux-native-acceptance/swap-app-binary.sh IN.deb APP_BINARY OUT.deb
# The copy keeps the package name and version, so the harness installs it like the release.
# Only the package file is written; nothing is installed or run here. A package made this way is
# for acceptance on a build host or a runner. It is never published and carries no signature.
set -euo pipefail

IN="${1:-}" APP="${2:-}" OUT="${3:-}"
[ -f "$IN" ] && [ -f "$APP" ] && [ -n "$OUT" ] || { echo "usage: $0 IN.deb APP_BINARY OUT.deb" >&2; exit 2; }
command -v dpkg-deb >/dev/null || { echo "dpkg-deb is required" >&2; exit 2; }
# An ELF file for this package's architecture, not a script or another platform's build.
[ "$(head -c 4 "$APP" | od -An -tx1 | tr -d ' \n')" = 7f454c46 ] || { echo "$APP is not an ELF executable" >&2; exit 1; }

TREE="$(mktemp -d "${TMPDIR:-/tmp}/k1l-swap.XXXXXX")"
trap 'rm -rf -- "${TREE:?}"' EXIT
dpkg-deb -R "$IN" "$TREE"
BIN="$TREE/usr/bin/citrate-core"
[ -f "$BIN" ] || { echo "$IN has no usr/bin/citrate-core" >&2; exit 1; }
# Byte 18 of an ELF header is e_machine (low byte): the build must be for the package's machine.
machine() { od -An -tx1 -j18 -N1 "$1" | tr -d ' \n'; }
[ "$(machine "$APP")" = "$(machine "$BIN")" ] || { echo "$APP is built for another architecture than $IN" >&2; exit 1; }
before="$(sha256sum <"$BIN" | cut -d' ' -f1)"
install -m 0755 "$APP" "$BIN"
after="$(sha256sum <"$BIN" | cut -d' ' -f1)"
[ "$before" != "$after" ] || { echo "$APP has the same bytes as the release's app executable; nothing to test" >&2; exit 1; }
# The package's own checksum list must name the new bytes, or dpkg --verify would flag the file.
if [ -f "$TREE/DEBIAN/md5sums" ]; then
  new="$(md5sum <"$BIN" | cut -d' ' -f1)"
  awk -v new="$new" '$2 == "usr/bin/citrate-core" { $1 = new; print $1 "  " $2; next } { print }' \
    "$TREE/DEBIAN/md5sums" >"$TREE/DEBIAN/md5sums.new"
  mv -- "$TREE/DEBIAN/md5sums.new" "$TREE/DEBIAN/md5sums"
fi
dpkg-deb --root-owner-group -Zgzip --build "$TREE" "$OUT" >/dev/null
echo "wrote $OUT: $(dpkg-deb -f "$OUT" Package Version | tr '\n' ' ')with usr/bin/citrate-core ${before:0:12} -> this build ${after:0:12}"
