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
//! Every secret-key operation (key generation, public-key derivation, ECDH) runs in libsecp256k1
//! through wallet-core's `Secp256k1Key`. The ECDH input to the KDF is the raw x-coordinate of the
//! shared point, as before, so invites sealed by earlier builds still open.
use aes_gcm::aead::generic_array::GenericArray;
use aes_gcm::aead::Aead;
use aes_gcm::{Aes256Gcm, KeyInit};
use citrate_wallet_core::Secp256k1Key;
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
}

/// Generate a fresh invite ephemeral keypair. Returns `(private key, public_key_hex)` — the private
/// key is persisted in `invites/pending.json`; the public key goes in the link (or the request).
pub fn new_invite_keypair() -> (InvitePrivKey, String) {
    let sk = Secp256k1Key::random();
    let priv_hex = hex::encode(&sk.secret_bytes()[..]);
    let pub_hex = hex::encode(sk.public_key_compressed());
    (InvitePrivKey::from_hex(priv_hex), pub_hex)
}

/// Seal `plaintext` to the invite's public key (hex, compressed SEC1). Invitee side.
pub fn seal_to(recipient_pub_hex: &str, plaintext: &[u8]) -> Result<Vec<u8>, String> {
    let pub_bytes = hex::decode(recipient_pub_hex.trim()).map_err(|_| "invite key is not hex")?;
    let eph = Secp256k1Key::random();
    let shared = eph
        .ecdh_x(&pub_bytes)
        .map_err(|_| "invite key is not a valid point")?;
    let key = derive_key(&shared[..]);
    let cipher = Aes256Gcm::new(GenericArray::from_slice(key.as_slice()));
    let mut nonce = [0u8; NONCE_LEN];
    OsRng.fill_bytes(&mut nonce);
    let ct = cipher
        .encrypt(GenericArray::from_slice(&nonce), plaintext)
        .map_err(|_| "seal: encrypt failed")?;
    let eph_pub = eph.public_key_compressed();
    let mut out = Vec::with_capacity(EPH_LEN + NONCE_LEN + ct.len());
    out.extend_from_slice(&eph_pub);
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&ct);
    Ok(out)
}

/// Open a sealed claim with the invite's private key (hex). Owner side. Fails closed on any tamper.
pub fn open_with(recipient_priv: &InvitePrivKey, sealed: &[u8]) -> Result<Vec<u8>, String> {
    if sealed.len() < EPH_LEN + NONCE_LEN {
        return Err("sealed claim is too short".into());
    }
    let priv_bytes = Zeroizing::new(
        hex::decode(recipient_priv.expose_hex().trim()).map_err(|_| "invite priv is not hex")?,
    );
    let sk =
        Secp256k1Key::from_slice(&priv_bytes).map_err(|_| "invite priv is not a valid scalar")?;
    let nonce = &sealed[EPH_LEN..EPH_LEN + NONCE_LEN];
    let ct = &sealed[EPH_LEN + NONCE_LEN..];
    let shared = sk
        .ecdh_x(&sealed[..EPH_LEN])
        .map_err(|_| "bad ephemeral key")?;
    let key = derive_key(&shared[..]);
    let cipher = Aes256Gcm::new(GenericArray::from_slice(key.as_slice()));
    cipher
        .decrypt(GenericArray::from_slice(nonce), ct)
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
mod tests {
    use super::*;

    /// The construction as earlier builds sealed it (k256 ECDH, raw x-coordinate). k256 is only
    /// the compatibility oracle here.
    fn k256_seal(recipient_pub_hex: &str, plaintext: &[u8]) -> Vec<u8> {
        use k256::elliptic_curve::sec1::ToEncodedPoint;
        let recipient =
            k256::PublicKey::from_sec1_bytes(&hex::decode(recipient_pub_hex).unwrap()).unwrap();
        let eph = k256::SecretKey::random(&mut OsRng);
        let shared = k256::ecdh::diffie_hellman(eph.to_nonzero_scalar(), recipient.as_affine());
        let key = derive_key(shared.raw_secret_bytes());
        let cipher = Aes256Gcm::new(GenericArray::from_slice(key.as_slice()));
        let nonce = [7u8; NONCE_LEN];
        let ct = cipher
            .encrypt(GenericArray::from_slice(&nonce), plaintext)
            .unwrap();
        let mut out = eph.public_key().to_encoded_point(true).as_bytes().to_vec();
        out.extend_from_slice(&nonce);
        out.extend_from_slice(&ct);
        out
    }

    fn k256_open(priv_hex: &str, sealed: &[u8]) -> Vec<u8> {
        let sk = k256::SecretKey::from_slice(&hex::decode(priv_hex).unwrap()).unwrap();
        let eph = k256::PublicKey::from_sec1_bytes(&sealed[..EPH_LEN]).unwrap();
        let shared = k256::ecdh::diffie_hellman(sk.to_nonzero_scalar(), eph.as_affine());
        let key = derive_key(shared.raw_secret_bytes());
        let cipher = Aes256Gcm::new(GenericArray::from_slice(key.as_slice()));
        cipher
            .decrypt(
                GenericArray::from_slice(&sealed[EPH_LEN..EPH_LEN + NONCE_LEN]),
                &sealed[EPH_LEN + NONCE_LEN..],
            )
            .unwrap()
    }

    /// Claims sealed by earlier (k256) builds still open, and claims sealed now open under the
    /// earlier construction: the KDF input is the same raw x-coordinate in both directions.
    #[test]
    fn seals_are_compatible_with_the_earlier_k256_construction() {
        for _ in 0..16 {
            let (priv_key, pub_hex) = new_invite_keypair();
            let claim = br#"{"group":"g1","token":"abc"}"#;
            let old = k256_seal(&pub_hex, claim);
            assert_eq!(open_with(&priv_key, &old).unwrap(), claim);
            let new = seal_to(&pub_hex, claim).unwrap();
            assert_eq!(k256_open(priv_key.expose_hex(), &new), claim);
        }
    }

    /// Fixed known answer, built outside Rust (Python: affine secp256k1 arithmetic, SHA-256 and
    /// AES-256-GCM from `cryptography`) with the earlier construction: recipient key 0x11..11,
    /// ephemeral key 0x22..22, nonce 0x07 x 12. The ECDH x-coordinate the KDF reads is pinned
    /// byte for byte, and the fixed seal opens.
    #[test]
    fn invite_seal_known_answer() {
        let recipient = Secp256k1Key::from_slice(&[0x11u8; 32]).expect("recipient");
        let eph = Secp256k1Key::from_slice(&[0x22u8; 32]).expect("ephemeral");
        let want_x = "77e0510d5042e2f5e9e59c977b81eeed590cf7d20c1c51da451a8eaa9fdc45ff";
        let x = recipient
            .ecdh_x(&eph.public_key_compressed())
            .expect("ecdh");
        assert_eq!(hex::encode(&x[..]), want_x);
        let k = k256::SecretKey::from_slice(&[0x11u8; 32]).expect("k256 recipient");
        let kp = k256::PublicKey::from_sec1_bytes(&eph.public_key_compressed()).expect("k256 eph");
        let kx = k256::ecdh::diffie_hellman(k.to_nonzero_scalar(), kp.as_affine());
        assert_eq!(hex::encode(kx.raw_secret_bytes()), want_x);

        let sealed = hex::decode(concat!(
            "02466d7fcae563e5cb09a0d1870bb580344804617879a14949cf22285f1bae3f27",
            "070707070707070707070707",
            "ea9d3ba9de59c758a55d33beaee411d12c9d25df80052f819fe635122ac6d540",
            "240957f0758c0fa547f7e837",
        ))
        .expect("hex");
        let priv_key = InvitePrivKey::from_hex("11".repeat(32));
        assert_eq!(
            open_with(&priv_key, &sealed).expect("opens"),
            br#"{"group":"g1","token":"abc"}"#
        );
    }

    /// A malformed recipient or ephemeral key is refused with the same errors as before.
    #[test]
    fn bad_points_are_refused() {
        // 0x05 is not a SEC1 point tag, so neither encoding can be a point.
        let bad_pub = format!("05{}", "11".repeat(32));
        assert_eq!(
            seal_to(&bad_pub, b"x").unwrap_err(),
            "invite key is not a valid point"
        );
        let (priv_key, _pub_hex) = new_invite_keypair();
        let mut sealed = vec![0x11u8; EPH_LEN + NONCE_LEN + 16];
        sealed[0] = 0x05;
        assert_eq!(
            open_with(&priv_key, &sealed).unwrap_err(),
            "bad ephemeral key"
        );
    }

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
