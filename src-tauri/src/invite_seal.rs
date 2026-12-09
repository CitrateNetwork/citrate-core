//! Sealing an invite request to the invite's key, and the inviter's answer to the requester's reply
//! key, so both can ride the relay's **server-blind** claims inbox (`invites`, D-12). The sender
//! seals to a public key it was given (the link's key, or the reply key inside the request); only
//! the holder of the matching private key (the inviter's `Invite`, or the requester's `MyRequest`)
//! can open it. The relay stores opaque bytes.
//!
//! Construction: ECIES over secp256k1 — a fresh ephemeral keypair per seal, ECDH against the recipient
//! key, a domain-separated SHA-256 of the shared secret as the AES-256-GCM key, and a random 96-bit
//! nonce. Wire layout: `eph_pubkey(33, compressed SEC1) ‖ nonce(12) ‖ AES-GCM ciphertext`.
//!
//! **L9-WP14 part 4a: hybrid invite keys (owner PQ rule).** An invite request rides the relay and
//! can be recorded now and decrypted later, so new invites also carry an X-Wing key (ML-KEM-768 +
//! X25519, citrate-pqc). [`new_hybrid_invite_keypair`] mints both keys; [`seal_to_hybrid`] seals a
//! CPE-1 object (domain `CITRINV\0`) to the X-Wing key after checking it against the SHA-256
//! digest the link carries (the 1216-byte key itself is too long for a link; it travels on the
//! relay's invite record, and the digest stops a relay from substituting its own). [`open_with`]
//! opens both: a CPE-1 object with the X-Wing seed, anything else with the secp256k1 key, so a
//! request sealed by an older app to the link's secp256k1 key still opens. A legacy ECIES seal
//! starts with a compressed point (`0x02`/`0x03`), never `CPE1`. The stored private key stays one
//! string: `<secp256k1 hex>` (legacy) or `<secp256k1 hex>:<X-Wing seed hex>`. Wiring (the link,
//! the relay record, the requester) is `invites` (part 4b).
use aes_gcm::aead::generic_array::GenericArray;
use aes_gcm::aead::Aead;
use aes_gcm::{Aes256Gcm, KeyInit};
use citrate_pqc::{envelope, kem};
use k256::ecdh::diffie_hellman;
use k256::elliptic_curve::sec1::ToEncodedPoint;
use k256::{PublicKey, SecretKey};
use rand::rngs::OsRng;
use rand::RngCore;
use sha2::{Digest, Sha256};
use zeroize::{Zeroize, Zeroizing};

const EPH_LEN: usize = 33; // compressed SEC1 public key
const NONCE_LEN: usize = 12;
const KDF_INFO: &[u8] = b"citrate-connect-s1-claim-v1";

/// Domain-separated KDF from the ECDH shared secret to the AES key (a one-shot; the ephemeral key is
/// never reused, so a single SHA-256 with a context tag is sufficient).
fn derive_key(shared: &[u8]) -> Zeroizing<[u8; 32]> {
    let mut h = Sha256::new();
    h.update(KDF_INFO);
    h.update(shared);
    let mut out = h.finalize();
    let mut k = Zeroizing::new([0u8; 32]);
    k.copy_from_slice(out.as_slice());
    out.as_mut_slice().zeroize();
    k
}

/// An invite's (or a request's reply) private key, hex, as persisted in `invites/pending.json`. The
/// buffer is wiped when dropped and `Debug` never prints it; it serializes as the bare hex string
/// so stored invites keep their format.
#[derive(Clone, Default)]
pub struct InvitePrivKey(Zeroizing<String>);

impl serde::Serialize for InvitePrivKey {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.0)
    }
}

impl<'de> serde::Deserialize<'de> for InvitePrivKey {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        String::deserialize(d).map(InvitePrivKey::from_hex)
    }
}

impl std::fmt::Debug for InvitePrivKey {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let state = if self.0.is_empty() {
            "empty"
        } else {
            "redacted"
        };
        f.debug_tuple("InvitePrivKey").field(&state).finish()
    }
}

impl zeroize::ZeroizeOnDrop for InvitePrivKey {}

impl InvitePrivKey {
    /// Wrap a private key given as hex (the string is moved in, not copied).
    pub fn from_hex(hex: String) -> Self {
        InvitePrivKey(Zeroizing::new(hex))
    }

    /// The private key as hex, for opening a sealed claim.
    pub fn expose_hex(&self) -> &str {
        &self.0
    }

    /// The secp256k1 part (the whole string for a legacy key).
    fn secp_hex(&self) -> &str {
        self.expose_hex().split(HYBRID_SEP).next().unwrap_or("")
    }

    /// The X-Wing seed, for a hybrid key.
    fn xwing_seed(&self) -> Option<Zeroizing<[u8; kem::SECRET_KEY_LEN]>> {
        let hex_seed = self.0.split(HYBRID_SEP).nth(1)?;
        let bytes = Zeroizing::new(hex::decode(hex_seed.trim()).ok()?);
        let mut seed = Zeroizing::new([0u8; kem::SECRET_KEY_LEN]);
        if bytes.len() != seed.len() {
            return None;
        }
        seed.copy_from_slice(&bytes);
        Some(seed)
    }
}

/// Generate a fresh invite ephemeral keypair. Returns `(private key, public_key_hex)` — the private
/// key is persisted in `invites/pending.json`; the public key goes in the link (or the request).
pub fn new_invite_keypair() -> (InvitePrivKey, String) {
    let sk = SecretKey::random(&mut OsRng);
    let pk = sk.public_key();
    let mut priv_bytes = sk.to_bytes();
    let priv_hex = hex::encode(priv_bytes.as_slice());
    priv_bytes.as_mut_slice().zeroize();
    let pub_hex = hex::encode(pk.to_encoded_point(true).as_bytes());
    (InvitePrivKey::from_hex(priv_hex), pub_hex)
}

/// Seal `plaintext` to the invite's public key (hex, compressed SEC1). Invitee side.
pub fn seal_to(recipient_pub_hex: &str, plaintext: &[u8]) -> Result<Vec<u8>, String> {
    let pub_bytes = hex::decode(recipient_pub_hex.trim()).map_err(|_| "invite key is not hex")?;
    let recipient =
        PublicKey::from_sec1_bytes(&pub_bytes).map_err(|_| "invite key is not a valid point")?;
    let eph = SecretKey::random(&mut OsRng);
    let shared = diffie_hellman(eph.to_nonzero_scalar(), recipient.as_affine());
    let key = derive_key(shared.raw_secret_bytes());
    let cipher = Aes256Gcm::new(GenericArray::from_slice(key.as_slice()));
    let mut nonce = [0u8; NONCE_LEN];
    OsRng.fill_bytes(&mut nonce);
    let ct = cipher
        .encrypt(GenericArray::from_slice(&nonce), plaintext)
        .map_err(|_| "seal: encrypt failed")?;
    let eph_pub = eph.public_key().to_encoded_point(true);
    let mut out = Vec::with_capacity(EPH_LEN + NONCE_LEN + ct.len());
    out.extend_from_slice(eph_pub.as_bytes());
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&ct);
    Ok(out)
}

/// Open a sealed claim with the invite's private key (hex). Owner side. Fails closed on any tamper.
pub fn open_with(recipient_priv: &InvitePrivKey, sealed: &[u8]) -> Result<Vec<u8>, String> {
    if sealed.starts_with(&envelope::MAGIC) {
        return open_hybrid(recipient_priv, sealed);
    }
    if sealed.len() < EPH_LEN + NONCE_LEN {
        return Err("sealed claim is too short".into());
    }
    let priv_bytes = Zeroizing::new(
        hex::decode(recipient_priv.secp_hex().trim()).map_err(|_| "invite priv is not hex")?,
    );
    let sk = SecretKey::from_slice(&priv_bytes).map_err(|_| "invite priv is not a valid scalar")?;
    let eph = PublicKey::from_sec1_bytes(&sealed[..EPH_LEN]).map_err(|_| "bad ephemeral key")?;
    let nonce = &sealed[EPH_LEN..EPH_LEN + NONCE_LEN];
    let ct = &sealed[EPH_LEN + NONCE_LEN..];
    let shared = diffie_hellman(sk.to_nonzero_scalar(), eph.as_affine());
    let key = derive_key(shared.raw_secret_bytes());
    let cipher = Aes256Gcm::new(GenericArray::from_slice(key.as_slice()));
    cipher
        .decrypt(GenericArray::from_slice(nonce), ct)
        .map_err(|_| "open: decrypt failed (wrong key or tampered)".into())
}

// ------------------------------------------------------------ L9-WP14 part 4a: hybrid keys
// Wired by `invites` (part 4b): new invites and requests mint hybrid keys and seal to them.

/// Separates the secp256k1 hex from the X-Wing seed hex in a stored hybrid private key.
const HYBRID_SEP: char = ':';
/// The CPE-1 domain of an invite request or answer sealed to an X-Wing key.
const INVITE_DOMAIN: envelope::Domain = envelope::Domain {
    magic: *b"CITRINV\0",
    hkdf_info: b"citrate.core.invite.claim.v2",
};
/// Associated data of every hybrid invite seal.
const INVITE_AAD: &[u8] = b"citrate.core.invite.claim.v2";
/// Domain label of the X-Wing public key digest the link carries.
const DIGEST_LABEL: &[u8] = b"citrate.core.invite.x-wing-pk.v1";

/// A new hybrid invite key: the private key to keep, the legacy secp256k1 public key (hex, for
/// requesters on an older app), the X-Wing public key (for the relay's invite record) and its
/// digest (for the link).
pub struct HybridInviteKey {
    pub priv_key: InvitePrivKey,
    pub ecies_pub_hex: String,
    pub xwing_pub: Vec<u8>,
    pub xwing_digest_hex: String,
}

/// SHA-256 over a domain label and the X-Wing public key: what an invite link carries.
pub fn xwing_digest_hex(xwing_pub: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(DIGEST_LABEL);
    h.update(xwing_pub);
    hex::encode(h.finalize())
}

/// Mint a hybrid invite key (secp256k1 for the legacy path, X-Wing for the post-quantum path).
pub fn new_hybrid_invite_keypair() -> HybridInviteKey {
    let (secp, ecies_pub_hex) = new_invite_keypair();
    let mut seed = Zeroizing::new([0u8; kem::SECRET_KEY_LEN]);
    OsRng.fill_bytes(&mut seed[..]);
    let (_, pk) = kem::from_seed(&seed);
    let xwing_pub = pk.as_bytes().to_vec();
    let stored = Zeroizing::new(format!(
        "{}{HYBRID_SEP}{}",
        secp.expose_hex(),
        hex::encode(&seed[..])
    ));
    HybridInviteKey {
        priv_key: InvitePrivKey::from_hex((*stored).clone()),
        ecies_pub_hex,
        xwing_digest_hex: xwing_digest_hex(&xwing_pub),
        xwing_pub,
    }
}

/// The X-Wing public key of a stored hybrid key (for the relay record), or `None` for a legacy key.
pub fn hybrid_public_of(priv_key: &InvitePrivKey) -> Option<Vec<u8>> {
    let seed = priv_key.xwing_seed()?;
    let (_, pk) = kem::from_seed(&seed);
    Some(pk.as_bytes().to_vec())
}

#[cfg_attr(not(test), allow(dead_code))]
/// The link digest of a stored hybrid key, or `None` for a legacy (secp256k1-only) key.
pub fn hybrid_digest_hex_of(priv_key: &InvitePrivKey) -> Option<String> {
    let seed = priv_key.xwing_seed()?;
    let (_, pk) = kem::from_seed(&seed);
    Some(xwing_digest_hex(pk.as_bytes()))
}

/// Seal `plaintext` to an X-Wing invite key, after checking it matches the digest from the link.
pub fn seal_to_hybrid(
    xwing_pub: &[u8],
    expected_digest_hex: &str,
    plaintext: &[u8],
) -> Result<Vec<u8>, String> {
    let digest = xwing_digest_hex(xwing_pub);
    // Both values are public (the link and the relay record), so a plain compare is fine.
    if digest != expected_digest_hex.trim().to_ascii_lowercase() {
        return Err("the invite key does not match the link".into());
    }
    let pk = kem::HybridPublicKey::from_bytes(xwing_pub)
        .map_err(|_| "the invite key is not an X-Wing key")?;
    envelope::seal(&pk, &INVITE_DOMAIN, INVITE_AAD, plaintext)
        .map_err(|_| "seal: encrypt failed".to_string())
}

fn open_hybrid(recipient_priv: &InvitePrivKey, sealed: &[u8]) -> Result<Vec<u8>, String> {
    let seed = recipient_priv
        .xwing_seed()
        .ok_or("this invite has no post-quantum key")?;
    let (sk, _) = kem::from_seed(&seed);
    envelope::open(&sk, &INVITE_DOMAIN, INVITE_AAD, sealed)
        .map(|pt| pt.to_vec())
        .map_err(|_| "open: decrypt failed (wrong key or tampered)".into())
}

/// The relay inbox key for an invite token: SHA-256 of the token. The token itself never reaches the
/// relay; both the invitee (submit) and the owner (poll) compute this over the same token.
pub fn token_hash(token: &str) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(token.as_bytes());
    let out = h.finalize();
    let mut k = [0u8; 32];
    k.copy_from_slice(&out);
    k
}

#[cfg(test)]
#[path = "invite_seal_hybrid_tests.rs"]
mod hybrid_tests;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seal_open_roundtrips_the_claim() {
        let (priv_hex, pub_hex) = new_invite_keypair();
        let claim = br#"{"group":"g1","token":"abc","address":"0xAA"}"#;
        let sealed = seal_to(&pub_hex, claim).unwrap();
        // The sealed blob is not the plaintext and carries the ephemeral pubkey + nonce prefix.
        assert!(sealed.len() > EPH_LEN + NONCE_LEN);
        assert_ne!(&sealed[EPH_LEN + NONCE_LEN..], &claim[..]);
        let opened = open_with(&priv_hex, &sealed).unwrap();
        assert_eq!(opened, claim);
    }

    #[test]
    fn open_fails_with_the_wrong_key() {
        let (_p1, pub1) = new_invite_keypair();
        let (priv2, _pub2) = new_invite_keypair(); // a different invite's key
        let sealed = seal_to(&pub1, b"secret claim").unwrap();
        assert!(open_with(&priv2, &sealed).is_err()); // wrong key → fail closed
    }

    #[test]
    fn open_fails_on_tamper() {
        let (priv_hex, pub_hex) = new_invite_keypair();
        let mut sealed = seal_to(&pub_hex, b"secret claim").unwrap();
        let last = sealed.len() - 1;
        sealed[last] ^= 0x01; // flip a ciphertext bit
        assert!(open_with(&priv_hex, &sealed).is_err()); // AEAD auth fails
    }

    /// The invite private key never shows in `Debug` output (logs, panics, error chains).
    #[test]
    fn invite_private_key_debug_is_redacted() {
        let (priv_key, _pub_hex) = new_invite_keypair();
        let hex = priv_key.expose_hex().to_string();
        assert_eq!(hex.len(), 64);
        let dbg = format!("{priv_key:?}");
        assert!(!dbg.contains(&hex), "private key in Debug: {dbg}");
        assert!(
            !dbg.contains(&hex[..16]),
            "private key prefix in Debug: {dbg}"
        );
    }

    /// The persisted form (pending.json) is still the bare hex string, so stored invites load and
    /// their claims still open after a round trip.
    #[test]
    fn invite_private_key_persists_as_hex_and_still_opens_claims() {
        let (priv_key, pub_hex) = new_invite_keypair();
        let json = serde_json::to_string(&priv_key).unwrap();
        assert_eq!(json, format!("\"{}\"", priv_key.expose_hex()));
        let back: InvitePrivKey = serde_json::from_str(&json).unwrap();
        let sealed = seal_to(&pub_hex, b"claim").unwrap();
        assert_eq!(open_with(&back, &sealed).unwrap(), b"claim");
        let empty: InvitePrivKey = serde_json::from_str("\"\"").unwrap();
        assert_eq!(empty.expose_hex(), "");
        assert!(
            open_with(&empty, &sealed).is_err(),
            "an empty key fails closed"
        );
        let junk = InvitePrivKey::from_hex("zz".into());
        assert!(
            open_with(&junk, &sealed).is_err(),
            "a non-hex key fails closed"
        );
    }

    /// The key types are wiped on drop (a type-level check: dropping the wrapper wipes the hex).
    #[test]
    fn invite_private_key_is_wiped_on_drop() {
        fn wipes_on_drop<T: zeroize::ZeroizeOnDrop>(_: &T) {}
        let (priv_key, _pub_hex) = new_invite_keypair();
        wipes_on_drop(&priv_key);
        wipes_on_drop(&derive_key(b"shared"));
    }

    #[test]
    fn token_hash_is_stable_and_matches_both_sides() {
        assert_eq!(token_hash("tok-123"), token_hash("tok-123"));
        assert_ne!(token_hash("tok-123"), token_hash("tok-124"));
    }
}
