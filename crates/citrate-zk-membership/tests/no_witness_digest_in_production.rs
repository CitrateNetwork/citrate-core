//! RED TEST (Codex review of #1534, P2): a digest over a private witness is test support only.
//! `Witness::fingerprint` must be compiled only with the `test-support` feature, which only this
//! crate's own dev-dependency enables, so no application build can hash a real witness.

#[test]
fn witness_fingerprint_is_test_support_only() {
    let src = include_str!("../src/secret.rs");
    let at = src
        .find("pub fn fingerprint")
        .expect("Witness::fingerprint exists for the snarkjs witness vectors");
    let before = &src[..at];
    let gate = before
        .rfind("#[cfg(feature = \"test-support\")]")
        .expect("fingerprint is gated by the test-support feature");
    assert!(
        !before[gate..].contains('}'),
        "the test-support gate applies to fingerprint itself, not an earlier item"
    );
    let manifest = include_str!("../Cargo.toml");
    assert!(
        manifest.contains("test-support = []"),
        "the feature is declared and enables nothing else"
    );
    assert!(
        !manifest.contains("default = [\"test-support\"]"),
        "never on by default"
    );
}
