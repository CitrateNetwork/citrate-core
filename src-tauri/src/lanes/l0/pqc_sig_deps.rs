//! L0-WP10m (L0 Cargo seam for L9-WP18 part 1, the post-quantum half of an update signature):
//! the `citrate-pqc` features L9's verifier needs are linked here, and nothing else. No call
//! site: the verifier is L9's (`lanes/l9/**`). These tests name what L9 uses, so a build that
//! loses a feature fails here first.
//!
//! - app: `citrate-pqc` at the same pinned rev gains `sig` (verify only: Ed25519 + ML-DSA-65 /
//!   SLH-DSA-SHA2-128s dual signatures, profile P-RELEASE).
//! - tests only: `sig` + `sign` as a dev-dependency (key generation and `sign_dual` make test feed
//!   entries). The app never signs: `sign` is not a feature of the normal dependency.
//!
//! Data source (Rule 7): none here; the updater feed is read by L9's later parts.

#[cfg(test)]
mod tests {
    use citrate_pqc::sig::{
        ed25519_public_key, sign_dual, verify_dual, DualPolicy, DualSignature, PqSigAlg,
        PqSigningKey,
    };
    use rand::rngs::OsRng;

    #[test]
    fn sig_feature_exposes_the_verifier_with_the_fips_sizes() {
        // FIPS 204 ML-DSA-65 and FIPS 205 SLH-DSA-SHA2-128s public key and signature lengths.
        assert_eq!(PqSigAlg::MlDsa65.public_key_len(), 1952);
        assert_eq!(PqSigAlg::MlDsa65.signature_len(), 3309);
        assert_eq!(PqSigAlg::SlhDsaSha2_128s.public_key_len(), 32);
        assert_eq!(PqSigAlg::SlhDsaSha2_128s.signature_len(), 7856);

        // An all-zero signature is refused under either policy (verify only, no key material).
        let sig = DualSignature {
            classical_ed25519: [0u8; 64],
            pq_alg: PqSigAlg::MlDsa65,
            pq: Vec::new(),
        };
        let ed_pk = ed25519_public_key(&[7u8; 32]);
        assert!(verify_dual(DualPolicy::ClassicalOnly, b"m", &sig, &ed_pk, None).is_err());
        assert!(verify_dual(DualPolicy::RequireBoth, b"m", &sig, &ed_pk, None).is_err());
    }

    #[test]
    fn sign_feature_is_linked_for_tests_and_round_trips() {
        let seed = [9u8; 32];
        let (pq, pq_pk) =
            PqSigningKey::generate(PqSigAlg::MlDsa65, &mut OsRng).expect("ML-DSA-65 keygen");
        let sig = sign_dual(&seed, &pq, b"feed entry", &mut OsRng).expect("dual sign");
        let ed_pk = ed25519_public_key(&seed);
        verify_dual(
            DualPolicy::RequireBoth,
            b"feed entry",
            &sig,
            &ed_pk,
            Some(&pq_pk),
        )
        .expect("both halves verify");
        assert!(
            verify_dual(
                DualPolicy::RequireBoth,
                b"other entry",
                &sig,
                &ed_pk,
                Some(&pq_pk)
            )
            .is_err(),
            "a signature over another message is refused"
        );
    }
}
