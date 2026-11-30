#!/usr/bin/env bash
# cx-copy-lint.sh — compliance guard for shipped copy (planset RT-4 / 06_SECURITY §3).
#
# The federation's public-copy rules bind CX surfaces: storage/training rewards are
# subsidy/grant-framed (D-22), reach is scoped to "your Groups" until the native<->web bridge
# exists (RT-6), and "up to 2000" only after the soak passes (RT-3). This greps shipped UI +
# machine-readable assets for forbidden phrasings and fails the build.
#
# L0-WP12 (v60) adds owner copy rules that apply to shipped strings only (string literals, template
# parts and JSX text of src/**/*.ts(x), read by scripts/cx-copy-strings.mjs; comments and identifiers
# are not copy): no internal QA term, no retired human-review acronym (HIC is the term), no
# post-quantum claim while release/flags.json PQC_CLAIMS_ALLOWED is false (E15.9: claims wait for
# PQC to ship), and, on the lines a change adds, no em-dash. Test files do not ship and are skipped.
#
#     scripts/cx-copy-lint.sh [--root <dir>]               # lints src/** and public/**
#     scripts/cx-copy-lint.sh --base <rev> [--root <dir>]  # also: no em-dash in added shipped copy
#     scripts/cx-copy-lint.sh --selftest                   # verifies the patterns fire, no repo state
set -euo pipefail
SCRIPTS="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd "$SCRIPTS/.." && pwd)"
STRINGS=(node "$SCRIPTS/cx-copy-strings.mjs")
NOT_SHIPPED=(--exclude='*.test.*' --exclude='*.spec.*' --exclude-dir=__snapshots__ --exclude-dir=node_modules)

# Forbidden case-insensitive regexes (extended). Keep each with a WHY so reviewers can amend.
FORBIDDEN=(
  'earn +salt +by +storing'          # D-22: it is a subsidy pool, not user earnings
  'pay +to +store'                    # D-22: the user posts a refundable bond, not a payment
  'get +paid +to +pin'                # D-22 framing
  'guaranteed +(salt|rewards?|returns?|income)'  # no guaranteed earnings (compliance)
  'day.?one +(cash|earnings?)'        # no day-one cash earnings
  'message +anyone +on +citrate'      # RT-6: reach not delivered until the web<->native bridge
)
# Shipped strings only (cx-copy-strings.mjs), each with its WHY.
STRING_FORBIDDEN=(
  'dog-?food'                                   # owner: unprofessional; say QA, UI testing or hands-on testing
  '(^|[^a-z_])hitl([^a-z_]|$)|human[- ]in[- ]the[- ]loop'  # owner: HIC (Human In Control) is the term, never the retired one
)
# Shipped strings, only while release/flags.json PQC_CLAIMS_ALLOWED is false (or unreadable).
# Space or hyphen only: copy writes "post-quantum"; keys and record kinds (post_quantum_kem) are not copy.
PQC_CLAIM_RE='post[- ]?quantum|quantum[- ]?(safe|proof|resistant|secure)'
# The one denial the owner wants on every classical-link screen (2026-11-30) is not a claim: that
# exact phrase (case as written) is removed from a string before the claim check, so any other
# post-quantum wording in the same string is still refused.
PQC_DENIAL='Encrypted, not post-quantum'
# Conditional: "up to 2000" (or 2,000) is allowed ONLY in files that carry the soak-proof tag.
SCALE_RE='up +to +2[,]?000'
SOAK_TAG='cx-scale-soak-proven'

lint_paths() {
  local paths=("$@") hits=0 re f line pqc
  for re in "${FORBIDDEN[@]}"; do
    while IFS= read -r f; do
      [[ -z "$f" ]] && continue
      echo "  FORBIDDEN COPY [$re]: $f" ; hits=1
    done < <(grep -rilE "${NOT_SHIPPED[@]}" "$re" "${paths[@]}" 2>/dev/null || true)
  done
  # scale claim: flag only if the file lacks the soak-proof tag
  while IFS= read -r f; do
    [[ -z "$f" ]] && continue
    grep -qi "$SOAK_TAG" "$f" 2>/dev/null && continue
    echo "  UNPROVEN SCALE CLAIM [$SCALE_RE, missing $SOAK_TAG]: $f" ; hits=1
  done < <(grep -rilE "${NOT_SHIPPED[@]}" "$SCALE_RE" "${paths[@]}" 2>/dev/null || true)
  # shipped strings: the owner word rules, and the PQC claim while claims are held
  local strings; strings="$("${STRINGS[@]}" strings "${paths[@]}")" || { echo "  cx-copy-strings failed" >&2; return 2; }
  for re in "${STRING_FORBIDDEN[@]}"; do
    while IFS= read -r line; do
      [[ -n "$line" ]] && { echo "  FORBIDDEN COPY [$re]: ${line%%: *}"; hits=1; }
    done < <(grep -iE "^[^:]+:[0-9]+: .*($re)" <<<"$strings" || true)
  done
  pqc="$("${STRINGS[@]}" flag PQC_CLAIMS_ALLOWED --root "$REPO_ROOT" 2>/dev/null || echo false)"
  if [[ "$pqc" != "true" ]]; then
    while IFS= read -r line; do
      [[ -n "$line" ]] && { echo "  PQC CLAIM WHILE PQC_CLAIMS_ALLOWED IS FALSE [$PQC_CLAIM_RE]: ${line%%: *}"; hits=1; }
    # sed, not ${strings//pat/}: bash 3.2 (macOS /bin/bash, the pre-push hook) is superlinear there.
    # The phrase has no sed metacharacters.
    done < <(sed "s/$PQC_DENIAL//g" <<<"$strings" | grep -iE "^[^:]+:[0-9]+: .*($PQC_CLAIM_RE)" || true)
  fi
  return $hits
}

selftest() {
  local tmp; tmp="$(mktemp -d)"
  printf 'You can earn SALT by storing files!\n' > "$tmp/bad1.tsx"
  printf 'Message anyone on Citrate.\n'          > "$tmp/bad2.tsx"
  printf 'Scale up to 2000 nodes.\n'             > "$tmp/bad3.md"      # no soak tag -> flagged
  printf 'Up to 2000 nodes. cx-scale-soak-proven\n' > "$tmp/ok1.md"   # tagged -> allowed
  printf 'The network rewards pinners for keeping data available.\n' > "$tmp/ok2.tsx"
  printf 'export const a = "we %s it";\n' "dog""food" > "$tmp/bad4.ts"
  printf 'export const b = "an %s step";\n' "HI""TL"  > "$tmp/bad5.ts"
  printf '// %s in a comment is not copy\n' "dog""food" > "$tmp/ok3.ts"
  printf 'expect(x).not.toContain("earn SALT by storing");\n' > "$tmp/ok4.test.ts"
  echo "cx-copy-lint --selftest"
  local out; out="$(lint_paths "$tmp" || true)"
  echo "$out"
  local ok=1
  grep -q 'bad1.tsx' <<<"$out" || { echo "  MISS: bad1"; ok=0; }
  grep -q 'bad2.tsx' <<<"$out" || { echo "  MISS: bad2"; ok=0; }
  grep -q 'bad3.md'  <<<"$out" || { echo "  MISS: bad3"; ok=0; }
  grep -q 'ok1.md'   <<<"$out" && { echo "  FALSE-POSITIVE: ok1 (tagged)"; ok=0; }
  grep -q 'ok2.tsx'  <<<"$out" && { echo "  FALSE-POSITIVE: ok2"; ok=0; }
  grep -q 'bad4.ts'  <<<"$out" || { echo "  MISS: bad4"; ok=0; }
  grep -q 'bad5.ts'  <<<"$out" || { echo "  MISS: bad5"; ok=0; }
  grep -q 'ok3.ts'   <<<"$out" && { echo "  FALSE-POSITIVE: ok3 (comment)"; ok=0; }
  grep -q 'ok4.test.ts' <<<"$out" && { echo "  FALSE-POSITIVE: ok4 (test file)"; ok=0; }
  rm -rf "$tmp"
  [[ $ok -eq 1 ]] && { echo "SELFTEST: PASS"; return 0; } || { echo "SELFTEST: FAIL"; return 1; }
}

main() {
  local base=""
  while [[ $# -gt 0 ]]; do
    case "$1" in
      --selftest) selftest; return ;;
      --root) REPO_ROOT="$(cd "${2:?--root needs a dir}" && pwd)"; shift 2 ;;
      --base) base="${2:?--base needs a rev}"; shift 2 ;;
      *) echo "usage: cx-copy-lint.sh [--root <dir>] [--base <rev>] | --selftest" >&2; return 2 ;;
    esac
  done
  local targets=() rc=0
  [[ -d "$REPO_ROOT/src" ]] && targets+=("$REPO_ROOT/src")
  [[ -d "$REPO_ROOT/public" ]] && targets+=("$REPO_ROOT/public")
  [[ ${#targets[@]} -eq 0 ]] && { echo "no shippable copy dirs found"; return 0; }
  lint_paths "${targets[@]}" || rc=$?
  if [[ -n "$base" ]]; then "${STRINGS[@]}" added-emdash --base "$base" --root "$REPO_ROOT" || rc=$((rc > 0 ? rc : $?)); fi
  if [[ $rc -eq 0 ]]; then
    echo "copy-lint OK: no forbidden reward/reach/scale phrasings or held claims in shipped copy"
  else
    echo "COPY-LINT FAILED: fix the phrasings above (planset RT-4 / 06 §3, L0-WP12)." >&2
    return 1
  fi
}
main "$@"
