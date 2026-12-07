//! L7-WP12 (pairing part): the pairing exchange travels inside citrate-pqc's hybrid session
//! (X-Wing: ML-KEM-768 + X25519, then HKDF-SHA-256 and AES-256-GCM frames), and the session is
//! authenticated by the issuer's pairing key over the handshake transcript.
//!
//! Why the signature: citrate-pqc's channel assumes an outer channel that already authenticates
//! both ends (libp2p Noise, WireGuard). The pairing TCP connection does not, so an unsigned
//! exchange would let a machine in the middle run one handshake with each side and read the link
//! (a bearer secret). The joiner holds the issuer's pairing public key from the link it was given
//! out of band, so the issuer signs the transcript and the joiner sends nothing secret until that
//! signature verifies. Two handshakes through a relay give two different transcripts, and the
//! relay cannot sign for the issuer.
//!
//! Wire, one line each (hex fields, `\n` terminated):
//!
//! ```text
//! joiner -> issuer  "CPAIR2 " nonce " " hex(msg1)            msg1 = X-Wing ephemeral public key
//! issuer -> joiner  "CPAIR2 " hex(msg2) " " hex(sig)         or a JSON JoinReply refusal
//!   T   = SHA-256("citrate/fleet-pair-pq/v2\0" || lp(nonce) || lp(issuer_pub) || lp(k) || lp(msg1) || lp(msg2))
//!   sig = Ed25519(pairing key, "citrate/fleet-pair-transcript/v2\0" || T)
//! joiner -> issuer  hex(sealed frame: JoinRequest v2 JSON)  only after sig verifies
//! issuer -> joiner  hex(sealed frame: JoinReply JSON)
//! ```
//!
//! The session binding folds the link nonce (joiner side) and the issuer's pairing public key
//! (issuer side) into every key, with the context `citrate fleet pairing v2`. `k` is the link's
//! 32-byte pairing secret (`PairClaim::k`): it reaches the joiner only inside the link and the
//! issuer re-derives it from the nonce, so it never crosses the connection. It is bound into the
//! transcript and, through citrate-pqc's `LinkAuth::PairingSecret` (L9-WP16 part 3, pqc#12,
//! pinned at 247d563e), into every session key: a side without it derives other keys and its
//! first frame fails both ways. An all-zero secret is refused. A v1 machine (JSON lines in the
//! clear) is refused with "update Citrate Core", never served in the clear.
//!
//! This covers the pairing channel only. Mesh links stay "Encrypted, not post-quantum" until the
//! cluster daemon carries the PQ inner channel (L9-WP16 part 2) and reports it per peer.

use citrate_pqc::channel::{
    server_respond, ChannelBinding, ClientHandshake, LinkAuth, PairingSecret, Session,
};
use citrate_pqc::PqcError;
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

/// The first word of every v2 handshake line.
pub const HELLO: &str = "CPAIR2";
/// The link context folded into the session keys.
const CONTEXT: &[u8] = b"citrate fleet pairing v2";
/// Domain separation for the transcript hash.
const TRANSCRIPT_DOMAIN: &[u8] = b"citrate/fleet-pair-pq/v2\0";
/// Largest handshake message either side accepts (X-Wing msg1 is 1221 bytes, msg2 1125).
const MAX_HANDSHAKE_MSG: usize = 2048;

/// Why the channel could not be set up or used. Secret-free.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PqPairError {
    /// A line was not the shape this protocol sends.
    Malformed,
    /// The transcript signature did not verify against the link's pairing key: the answer did
    /// not come from the machine that made the link (or something in between changed it).
    NotAuthentic,
    /// citrate-pqc refused (bad message, failed frame, closed session).
    Crypto(PqcError),
}

impl From<PqcError> for PqPairError {
    fn from(e: PqcError) -> Self {
        PqPairError::Crypto(e)
    }
}

/// The joiner's first line, parsed by the issuer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Hello {
    pub nonce: String,
    pub msg1: Vec<u8>,
}

fn lp(h: &mut Sha256, x: &[u8]) {
    // Every input is bounded far below 4 GiB (nonce 32, key 64 hex, messages MAX_HANDSHAKE_MSG).
    h.update((x.len() as u32).to_be_bytes());
    h.update(x);
}

/// The transcript both sides compute: link nonce, issuer pairing key, the link's pairing secret,
/// both handshake messages.
pub fn transcript(
    nonce: &str,
    issuer_pub: &str,
    secret: &[u8; 32],
    msg1: &[u8],
    msg2: &[u8],
) -> [u8; 32] {
    let mut h = Sha256::new();
    h.update(TRANSCRIPT_DOMAIN);
    lp(&mut h, nonce.as_bytes());
    lp(&mut h, issuer_pub.as_bytes());
    lp(&mut h, secret);
    lp(&mut h, msg1);
    lp(&mut h, msg2);
    h.finalize().into()
}

/// The session binding: both ids, the pairing context, and the link's pairing secret in the key
/// schedule (the pairing TCP connection authenticates nobody, so `LinkAuth::OuterChannel` would
/// let a machine in the middle read the link).
fn binding(local: &str, remote: &str, secret: &[u8; 32]) -> Result<ChannelBinding, PqPairError> {
    Ok(ChannelBinding {
        local_id: local.as_bytes().to_vec(),
        remote_id: remote.as_bytes().to_vec(),
        context: CONTEXT,
        auth: LinkAuth::PairingSecret(PairingSecret::from_bytes(secret)?),
    })
}

fn nonce_ok(n: &str) -> bool {
    n.len() == 32 && n.bytes().all(|b| b.is_ascii_hexdigit())
}

fn unhex(s: &str) -> Result<Vec<u8>, PqPairError> {
    if s.len() > 2 * MAX_HANDSHAKE_MSG {
        return Err(PqPairError::Malformed);
    }
    hex::decode(s).map_err(|_| PqPairError::Malformed)
}

/// Joiner: start the handshake for the link `nonce`. Returns the state and the line to send.
pub fn start(nonce: &str) -> Result<(ClientHandshake, Vec<u8>, String), PqPairError> {
    if !nonce_ok(nonce) {
        return Err(PqPairError::Malformed);
    }
    let (hs, msg1) = ClientHandshake::start(&mut rand::rngs::OsRng)?;
    let line = format!("{HELLO} {nonce} {}", hex::encode(&msg1));
    Ok((hs, msg1, line))
}

/// Issuer: is this line a v2 hello? `None` means "not v2" (the caller decides v1 or junk).
pub fn parse_hello(line: &str) -> Option<Result<Hello, PqPairError>> {
    let rest = line.strip_prefix(HELLO)?.strip_prefix(' ')?;
    let mut parts = rest.split(' ');
    let (Some(nonce), Some(m1), None) = (parts.next(), parts.next(), parts.next()) else {
        return Some(Err(PqPairError::Malformed));
    };
    if !nonce_ok(nonce) {
        return Some(Err(PqPairError::Malformed));
    }
    Some(unhex(m1).map(|msg1| Hello {
        nonce: nonce.to_string(),
        msg1,
    }))
}

/// Issuer: answer a hello. `sign` signs the transcript with the pairing key (see
/// `PairIssuer::sign_transcript`). Returns the line to send and the session.
pub fn respond(
    hello: &Hello,
    issuer_pub: &str,
    secret: &[u8; 32],
    sign: impl FnOnce(&[u8; 32]) -> [u8; 64],
) -> Result<(String, Session), PqPairError> {
    let b = binding(issuer_pub, &hello.nonce, secret)?;
    let (msg2, session) = server_respond(&b, &hello.msg1, &mut rand::rngs::OsRng)?;
    let t = transcript(&hello.nonce, issuer_pub, secret, &hello.msg1, &msg2);
    let sig = sign(&t);
    let line = format!("{HELLO} {} {}", hex::encode(&msg2), hex::encode(sig));
    Ok((line, session))
}

/// Joiner: finish with the issuer's answer line. `verify` checks the transcript signature against
/// the link's pairing key (see `fleet_pairing::verify_transcript`); nothing is sealed before it
/// passes.
#[allow(clippy::too_many_arguments)]
pub fn finish(
    hs: ClientHandshake,
    nonce: &str,
    issuer_pub: &str,
    secret: &[u8; 32],
    msg1: &[u8],
    line: &str,
    verify: impl FnOnce(&[u8; 32], &[u8]) -> bool,
) -> Result<Session, PqPairError> {
    let rest = line
        .strip_prefix(HELLO)
        .and_then(|r| r.strip_prefix(' '))
        .ok_or(PqPairError::Malformed)?;
    let mut parts = rest.split(' ');
    let (Some(m2), Some(s), None) = (parts.next(), parts.next(), parts.next()) else {
        return Err(PqPairError::Malformed);
    };
    let msg2 = unhex(m2)?;
    let sig = unhex(s)?;
    let t = transcript(nonce, issuer_pub, secret, msg1, &msg2);
    if !verify(&t, &sig) {
        return Err(PqPairError::NotAuthentic);
    }
    Ok(hs.finish(&binding(nonce, issuer_pub, secret)?, &msg2)?)
}

/// Seal one message as a hex line (no newline).
pub fn seal_line(session: &mut Session, pt: &[u8]) -> Result<String, PqPairError> {
    Ok(hex::encode(session.seal_frame(pt)?))
}

/// Open one hex line sealed by the other side.
pub fn open_line(session: &mut Session, line: &str) -> Result<Zeroizing<Vec<u8>>, PqPairError> {
    let frame = Zeroizing::new(hex::decode(line).map_err(|_| PqPairError::Malformed)?);
    Ok(session.open_frame(&frame)?)
}

#[cfg(test)]
mod tests {
    include!("pq_pair_tests.rs");
}
