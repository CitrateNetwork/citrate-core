#!/usr/bin/env bash
# B17: name the one runtime-deps asset a release job stages for a sidecar, from the exact asset
# list the job downloaded and verified (verify-runtime-deps.sh), never from a filename glob.
#
# Usage: pinned-sidecar-asset.sh <sidecar> <target-triple> <asset>...
# Prints the single asset named <sidecar>-<triple>-<rev12> or, for a rebuilt non-node sidecar
# (#1541, sidecar-pins.yml digest_asset_name), <sidecar>-<triple>-<rev12>-sha256-<64 hex>.
# Fails closed when no asset or more than one asset names that sidecar for that target, so a
# manifest that moves one sidecar to its digest-qualified name stages exactly that file.
set -euo pipefail
[ "$#" -ge 3 ] || { echo "::error::usage: pinned-sidecar-asset.sh <sidecar> <target-triple> <asset>..." >&2; exit 2; }
sidecar="$1"; triple="$2"; shift 2
prefix="$sidecar-$triple-"
found=()
for a in "$@"; do
  case "$a" in
    "$prefix"*)
      rest="${a#"$prefix"}"
      if [[ "$rest" =~ ^[0-9a-f]{12}(-sha256-[0-9a-f]{64})?$ ]]; then found+=("$a"); fi
      ;;
  esac
done
if [ "${#found[@]}" -ne 1 ]; then
  echo "::error::expected exactly one pinned runtime-deps asset for $sidecar on $triple, found ${#found[@]}${found[*]:+: ${found[*]}}" >&2
  exit 1
fi
printf '%s\n' "${found[0]}"
