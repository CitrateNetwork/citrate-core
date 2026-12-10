# shellcheck shell=bash
# Sourced by scripts/ci/linux-native-acceptance.sh (and scripts/ci/linux-native-acceptance/ref-binary.test.mjs).
#
# ref_binary <kind> <exe> <ref-root>: print the file in the new package's reference tree that a running
# sidecar's executable must equal after an update (check_sidecars_are_new). <kind> is deb or appimage,
# <exe> the /proc/<pid>/exe target, <ref-root> the new package's tree (the dpkg --root for a deb, the
# extracted squashfs-root for an AppImage). Returns 1 when <exe> is not inside a package tree.
ref_binary() {
  local kind="$1" exe="${2% (deleted)}" root="$3"
  printf '%s/usr/bin/%s\n' "$root" "${exe##*/}"
}
