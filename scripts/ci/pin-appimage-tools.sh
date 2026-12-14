#!/usr/bin/env bash
# Verify exact AppImage helper bytes before Tauri can use its writable tool cache.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd)"
PINS="$ROOT/release/appimage-tools.pins"

fail() { printf 'appimage-tools: %s\n' "$*" >&2; exit 1; }
verify() {
  local kind="$1" expected="$2" path="$3" actual magic
  [[ "$expected" =~ ^[0-9a-f]{64}$ ]] || fail "invalid SHA-256 pin"
  [ -s "$path" ] || fail "missing or empty helper: $path"
  actual="$(shasum -a 256 "$path" | cut -d' ' -f1)"
  [ "$actual" = "$expected" ] || fail "SHA-256 checksum mismatch: $path"
  case "$kind" in
    elf)
      magic="$(head -c 4 "$path" | od -An -tx1 | tr -d ' \n')"
      [ "$magic" = 7f454c46 ] || fail "non-ELF helper content: $path"
      ;;
    shell)
      [ "$(head -c 2 "$path")" = '#!' ] || fail "non-shell helper content: $path"
      bash -n "$path" || fail "invalid shell helper: $path"
      ;;
    *) fail "unknown helper kind: $kind" ;;
  esac
}

case "${1:-}" in
  verify)
    [ "$#" -eq 4 ] || fail "usage: $0 verify elf|shell SHA256 FILE"
    verify "$2" "$3" "$4"
    ;;
  prepare)
    [ "$#" -eq 3 ] || fail "usage: $0 prepare x86_64|aarch64 XDG_CACHE_HOME"
    arch="$2" cache_base="$3"
    case "$arch" in x86_64|aarch64) ;; *) fail "unsupported architecture: $arch" ;; esac
    [ -n "$cache_base" ] || fail "empty XDG_CACHE_HOME"
    cache="$cache_base/tauri"
    umask 077
    mkdir -p "$cache"
    tmp=""
    trap '[ -z "$tmp" ] || rm -f "$tmp"' EXIT
    seen='|'
    while read -r target kind name expected url; do
      case "$target" in ''|\#*) continue ;; esac
      [ "$target" = any ] || [ "$target" = "$arch" ] || continue
      [[ "$name" =~ ^[A-Za-z0-9._-]+$ ]] || fail "invalid cache filename: $name"
      case "$name" in
        "AppRun-$arch"|"linuxdeploy-$arch.AppImage"|linuxdeploy-plugin-gtk.sh|linuxdeploy-plugin-gstreamer.sh|linuxdeploy-plugin-appimage.AppImage) ;;
        *) fail "unexpected helper name: $name" ;;
      esac
      [[ "$seen" != *"|$name|"* ]] || fail "duplicate helper pin: $name"
      seen="$seen$name|"
      [[ "$url" == https://* ]] || fail "non-HTTPS helper URL: $name"
      path="$cache/$name"
      [ ! -L "$path" ] || fail "symlinked helper cache entry: $name"
      # `verify` ends the shell it runs in when it refuses a file, so each check runs in its own
      # subshell: a refusal here is an answer, and the cleanup below still happens.
      if [ -f "$path" ]; then
        if (verify "$kind" "$expected" "$path") 2>/dev/null; then continue; fi
        printf 'appimage-tools: cached %s does not match its pin; fetching the pinned file again\n' "$name" >&2
      fi
      tmp="$(mktemp "$cache/.download.XXXXXX")"
      if ! curl --fail --location --silent --show-error --retry 2 --max-time 180 --output "$tmp" "$url"; then
        rm -f "$tmp"; tmp=""
        fail "download failed: $name"
      fi
      if ! reason="$( (verify "$kind" "$expected" "$tmp") 2>&1 )"; then
        rm -f "$tmp"; tmp=""
        fail "download of $name refused (${reason#appimage-tools: }); the cache was not changed"
      fi
      chmod 0755 "$tmp"
      mv -f "$tmp" "$path"
      tmp=""
    done < "$PINS"
    for required in "AppRun-$arch" "linuxdeploy-$arch.AppImage" linuxdeploy-plugin-gtk.sh linuxdeploy-plugin-gstreamer.sh linuxdeploy-plugin-appimage.AppImage; do
      [[ "$seen" == *"|$required|"* ]] || fail "missing required helper pin: $required"
    done
    ;;
  *) fail "usage: $0 verify elf|shell SHA256 FILE | prepare ARCH XDG_CACHE_HOME" ;;
esac
