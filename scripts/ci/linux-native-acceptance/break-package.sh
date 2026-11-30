#!/usr/bin/env bash
# created: 2026-11-30 | branch: feat/v60-l0-wp21b-lq-wp15-branch-build | author: Larry Klosowski (Claude Opus 5.5, RUNTIME-PROOF lane for LQ-WP15)
# status: active
#
# break-package.sh — the negative control of the branch-build acceptance job (LQ-WP15): write a
# copy of a Citrate Core .deb in which one sidecar cannot start (its binary is replaced by a stub
# that exits 3 at once), so packaged acceptance on that copy must FAIL at launch. The job runs the
# harness on this copy before it runs it on the real build: a gate that passes a build whose node
# never starts proves nothing.
#
# Usage: scripts/ci/linux-native-acceptance/break-package.sh IN.deb OUT.deb [sidecar]
#   sidecar  usr/bin/<name> to replace (default citrate, the node the harness requires)
# The copy keeps the package name and version, so the harness installs it like the real build.
# Only the package file is written; nothing is installed or run here.
set -euo pipefail

IN="${1:-}" OUT="${2:-}" SIDECAR="${3:-citrate}"
[ -f "$IN" ] && [ -n "$OUT" ] || { echo "usage: $0 IN.deb OUT.deb [sidecar]" >&2; exit 2; }
case "$SIDECAR" in ''|*/*|.*) echo "bad sidecar name: $SIDECAR" >&2; exit 2 ;; esac
command -v dpkg-deb >/dev/null || { echo "dpkg-deb is required" >&2; exit 2; }

TREE="$(mktemp -d "${TMPDIR:-/tmp}/k1l-break.XXXXXX")"
trap 'rm -rf -- "${TREE:?}"' EXIT
dpkg-deb -R "$IN" "$TREE"
BIN="$TREE/usr/bin/$SIDECAR"
[ -f "$BIN" ] || { echo "$IN has no usr/bin/$SIDECAR" >&2; exit 1; }
before="$(sha256sum <"$BIN" | cut -d' ' -f1)"
cat >"$BIN" <<EOF
#!/bin/sh
echo "k1l negative control: $SIDECAR was replaced so it cannot start" >&2
exit 3
EOF
chmod 0755 "$BIN"
after="$(sha256sum <"$BIN" | cut -d' ' -f1)"
[ "$before" != "$after" ] || { echo "the stub has the same bytes as $SIDECAR" >&2; exit 1; }
dpkg-deb --root-owner-group -Zgzip --build "$TREE" "$OUT" >/dev/null
echo "wrote $OUT: $(dpkg-deb -f "$OUT" Package Version | tr '\n' ' ')with usr/bin/$SIDECAR ${before:0:12} -> stub ${after:0:12}"
