---
created: 2026-12-09
branch: feat/v60-l0-wp10w-identity-dual-jws
author: Larry Klosowski
status: accepted
planset: 2026-11-07-v060 (lanes/L0_INTEGRATION_SEAMS.md L0-WP10w; owner decisions R3.5, R6.1, R7.7)
---

# ADR 2026-12-09: the "kid-less token, single-key JWKS, accepted" positive control superseded

## Context

L0-WP10w (#1615) makes Core require both halves of a dual-signed identity token: the RS256
signature (RSA-3072 or larger) and the detached ML-DSA-65 signature (`citrate_pq_sig`) under the
identity key pinned in the build. Both halves are checked by `citrate_pqc::jws::verify_dual_compact`,
which binds each signature to the key its header names. The identity authority always sets `kid`
(citrate-identity #80), so a token whose RS256 header carries no `kid` is outside the dual rule.

One kit OIDC test was a positive control for the old single-signature rule: a kid-less token
against a single-key JWKS signed in. Under the dual rule that sign-in must fail, so the test's
name and assertion both state something that is no longer true.

## Decision

Axis: removed tests (the `lq / ratchet` rule "a test the diff removes and does not add back").
No count axis goes down; the PR adds 13 tests (7 `cv_*` in kit, 6 `cv_*` in L6 social) and renames one.

Removed test, and what replaces it:

- `oidc2_kidless_token_single_key_jwks_accepted` (kit/src/oidc_tests.rs) is replaced by
  `oidc2_kidless_token_single_key_jwks_refused_under_the_dual_rule` in the same file. It drives
  the same mock authority with the same kid-less, single-key setup (real RSA key, real RS256 and
  ML-DSA-65 signatures) and asserts that `login_with` returns `AuthError::IdTokenInvalid`.

The other kid checks are unchanged: `oidc2_kidless_token_multikey_jwks_is_rejected` still pins the
multi-key case, and the new `cv_*` tests pin the dual rule's positive path (a dual-signed token with
`kid` signs in) and each refusal (RSA-only, unpinned ML-DSA key, ML-DSA half over another payload,
empty pin).

## Consequences

- A token from an authority that omits `kid` cannot sign in to Core. The only authority Core
  trusts (auth.citrate.ai, identity #80) always sets it, so no supported sign-in changes.
- The positive-path coverage the old control gave (a real token validates end to end) is now
  carried by the dual-signed positive test.
