# shellcheck shell=bash
# Sourced by scripts/ci/linux-native-acceptance.sh (and scripts/ci/linux-native-acceptance/ref-binary.test.mjs).
#
# ref_binary <kind> <exe> <ref-root>: print the file in the new package's reference tree that a running
# sidecar's executable must equal after an update (check_sidecars_are_new). <kind> is deb or appimage,
# <exe> the /proc/<pid>/exe target, <ref-root> the new package's tree (the dpkg --root for a deb, the
# extracted squashfs-root for an AppImage). The reference is the file at the SAME path inside the
# package: the AppImage ships llama-server twice (usr/bin, rpath-patched by the bundler, and
# usr/lib/Citrate Core/llama, the runtime the app starts), so usr/bin/<name> is not always it.
# Returns 1 when <exe> is not inside a package tree (an old or foreign binary then fails the check).
ref_binary() {
  local kind="$1" exe="${2% (deleted)}" root="$3" rel=""
  case "$kind:$exe" in
    deb:*/root-deb/*) rel="${exe#*/root-deb/}" ;;
    appimage:*/appimage_extracted_*/*) rel="${exe#*/appimage_extracted_*/}" ;;
    appimage:*/squashfs-root/*) rel="${exe#*/squashfs-root/}" ;;
  esac
  [ -n "$rel" ] || return 1
  case "/$rel/" in */../* | */./*) return 1 ;; esac
  printf '%s/%s\n' "$root" "$rel"
}
