//! The identity authority's ML-DSA-65 token key, PINNED in this build (CONSUMER-VERIFIERS;
//! owner decisions 2026-12-08 round 6 item 1 and round 7 item 7).
//!
//! auth.citrate.ai signs every token twice (RS256 RSA-3072 + ML-DSA-65; citrate-identity
//! `docs/DUAL_SIGNED_TOKENS.md`). Core REQUIRES the ML-DSA-65 half and trusts only the key pinned
//! here: `/jwks` arrives over classical TLS, so the published key alone is not trusted.
//!
//! Format (`citrate_pqc::jws`): `<kid>:<base64url ML-DSA-65 public key, 1952 bytes>`, optionally
//! `,<kid>:<key>` for one rotation successor. The key is minted at the soak key sitting
//! (2026-12-15/16) and its public half is written here before the release build. EMPTY means
//! every identity token (sign-in, refresh, LinkedIn link) is refused with a clear error; there is
//! no RSA-only fallback and no environment override. Rotating the key needs an app release.
//!
//! Pin location for the sitting's "pin the public halves" step:
//! `citrate-core kit/src/identity_pq_pin.rs` `IDENTITY_PQ_PIN`.

/// The pinned identity ML-DSA-65 key(s). Empty until the soak key sitting.
pub const IDENTITY_PQ_PIN: &str = "";
