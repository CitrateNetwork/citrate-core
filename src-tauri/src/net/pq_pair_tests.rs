// L7-WP12 (pairing part): the hybrid pairing channel, sans IO. Written red-first.

use super::*;
use crate::fleet_pairing::{verify_transcript, PairIssuer};

const NONCE: &str = "00112233445566778899aabbccddeeff";
const K: [u8; 32] = [0x5a; 32];

fn issuer() -> PairIssuer {
    PairIssuer::from_seed([5u8; 32])
}

/// Runs a whole handshake with `iss` answering and the joiner checking against `expect_pub`.
fn handshake(
    iss: &PairIssuer,
    expect_pub: &str,
) -> Result<(Session, Session), PqPairError> {
    let (hs, msg1, line) = start(NONCE)?;
    let hello = parse_hello(&line).expect("v2 hello")?;
    let (answer, issuer_side) = respond(&hello, &iss.public_hex(), &K, |t| iss.sign_transcript(t))?;
    let joiner_side = finish(hs, NONCE, expect_pub, &K, &msg1, &answer, |t, sig| {
        verify_transcript(expect_pub, sig, t)
    })?;
    Ok((joiner_side, issuer_side))
}

#[test]
fn pairing_transcript_binds_nonce_and_issuer_pub() {
    let base = transcript(NONCE, "ab", &K, b"m1", b"m2");
    assert_ne!(base, transcript("ffeeddccbbaa99887766554433221100", "ab", &K, b"m1", b"m2"));
    assert_ne!(base, transcript(NONCE, "ac", &K, b"m1", b"m2"));
    assert_ne!(base, transcript(NONCE, "ab", &[0x5b; 32], b"m1", b"m2"));
    assert_ne!(base, transcript(NONCE, "ab", &K, b"m1x", b"m2"));
    assert_ne!(base, transcript(NONCE, "ab", &K, b"m1", b"m2x"));
    // Length prefixes: moving a byte between fields changes the transcript.
    assert_ne!(
        transcript(NONCE, "ab", &K, b"m1", b"m2"),
        transcript(NONCE, "a", &K, b"bm1", b"m2")
    );
    assert_ne!(
        transcript(NONCE, "ab", &K, b"m1m", b"2"),
        transcript(NONCE, "ab", &K, b"m1", b"m2")
    );
}

#[test]
fn a_signed_hybrid_session_carries_both_directions() {
    let iss = issuer();
    let (mut j, mut i) = handshake(&iss, &iss.public_hex()).expect("handshake");
    let up = seal_line(&mut j, b"join request").expect("seal");
    assert_eq!(&open_line(&mut i, &up).expect("open")[..], b"join request");
    let down = seal_line(&mut i, b"join reply").expect("seal");
    assert_eq!(&open_line(&mut j, &down).expect("open")[..], b"join reply");
    // The sealed line does not carry the plaintext.
    assert!(!up.contains(&hex::encode(b"join request")));
}

#[test]
fn a_transcript_signed_by_another_key_is_not_authentic() {
    let iss = issuer();
    let other = PairIssuer::from_seed([6u8; 32]);
    // The link names `iss`; `other` answers.
    assert_eq!(
        handshake(&other, &iss.public_hex()).err(),
        Some(PqPairError::NotAuthentic)
    );
}

#[test]
fn a_hello_whose_nonce_was_changed_on_the_way_is_not_authentic() {
    let iss = issuer();
    let (hs, msg1, line) = start(NONCE).expect("start");
    let mut hello = parse_hello(&line).expect("v2").expect("hello");
    hello.nonce = "ffeeddccbbaa99887766554433221100".into();
    let (answer, _) =
        respond(&hello, &iss.public_hex(), &K, |t| iss.sign_transcript(t)).expect("respond");
    assert_eq!(
        finish(hs, NONCE, &iss.public_hex(), &K, &msg1, &answer, |t, sig| {
            verify_transcript(&iss.public_hex(), sig, t)
        })
        .err(),
        Some(PqPairError::NotAuthentic)
    );
}

#[test]
fn a_tampered_sealed_line_is_refused_and_closes_the_session() {
    let iss = issuer();
    let (mut j, mut i) = handshake(&iss, &iss.public_hex()).expect("handshake");
    let mut up = seal_line(&mut j, b"join request").expect("seal").into_bytes();
    let last = up.len() - 1;
    up[last] = if up[last] == b'0' { b'1' } else { b'0' };
    let up = String::from_utf8(up).expect("hex");
    assert!(matches!(open_line(&mut i, &up), Err(PqPairError::Crypto(_))));
    // Closed for good: even a genuine next frame fails.
    let next = seal_line(&mut j, b"again").expect("seal");
    assert!(open_line(&mut i, &next).is_err());
}

#[test]
fn hello_lines_are_parsed_strictly() {
    // Not v2: the caller decides (v1 JSON or junk).
    assert!(parse_hello("{\"v\":1}").is_none());
    assert!(parse_hello("GET / HTTP/1.1").is_none());
    assert!(parse_hello("CPAIR2").is_none());
    // v2 but malformed.
    for bad in [
        "CPAIR2 ",
        "CPAIR2 00112233445566778899aabbccddeeff",
        "CPAIR2 0011 abcd",
        "CPAIR2 zz112233445566778899aabbccddeeff abcd",
        "CPAIR2 00112233445566778899aabbccddeeff xyz",
        "CPAIR2 00112233445566778899aabbccddeeff ab cd",
    ] {
        assert_eq!(parse_hello(bad), Some(Err(PqPairError::Malformed)), "{bad}");
    }
    let long = format!("CPAIR2 {NONCE} {}", "ab".repeat(MAX_HANDSHAKE_MSG + 1));
    assert_eq!(parse_hello(&long), Some(Err(PqPairError::Malformed)));
    // A start() line parses back to its nonce and message.
    let (_hs, msg1, line) = start(NONCE).expect("start");
    assert_eq!(
        parse_hello(&line),
        Some(Ok(Hello {
            nonce: NONCE.into(),
            msg1
        }))
    );
    assert_eq!(start("not-a-nonce").err(), Some(PqPairError::Malformed));
}

#[test]
fn an_answer_without_the_links_secret_is_not_authentic() {
    // The issuer signs, but over a transcript with another pairing secret than the joiner's link
    // holds (what a relay that never saw the link would have to use).
    let iss = issuer();
    let (hs, msg1, line) = start(NONCE).expect("start");
    let hello = parse_hello(&line).expect("v2").expect("hello");
    let (answer, _) =
        respond(&hello, &iss.public_hex(), &[0x11u8; 32], |t| iss.sign_transcript(t)).expect("respond");
    assert_eq!(
        finish(hs, NONCE, &iss.public_hex(), &K, &msg1, &answer, |t, sig| {
            verify_transcript(&iss.public_hex(), sig, t)
        })
        .err(),
        Some(PqPairError::NotAuthentic)
    );
}

// L7-WP12c: the link's pairing secret is in the session key schedule (citrate-pqc
// `LinkAuth::PairingSecret`, pqc#12), not only in the signed transcript. Red on citrate-pqc
// 2091bc9a, whose keys do not take it.

#[test]
fn a_session_keyed_with_another_pairing_secret_cannot_open_a_frame() {
    // The signature check is bypassed on purpose: this pins the key schedule alone, so a side
    // that got past authentication without the link's secret still reads nothing.
    let iss = issuer();
    let (hs, msg1, line) = start(NONCE).expect("start");
    let hello = parse_hello(&line).expect("v2").expect("hello");
    let (answer, mut issuer_side) =
        respond(&hello, &iss.public_hex(), &K, |t| iss.sign_transcript(t)).expect("respond");
    let mut joiner_side = finish(
        hs,
        NONCE,
        &iss.public_hex(),
        &[0x5b; 32],
        &msg1,
        &answer,
        |_, _| true,
    )
    .expect("finish (signature not checked here)");
    let down = seal_line(&mut issuer_side, b"join reply").expect("seal");
    assert!(
        open_line(&mut joiner_side, &down).is_err(),
        "a session without the link's pairing secret must not read the issuer's frames"
    );
    let up = seal_line(&mut joiner_side, b"join request").expect("seal");
    assert!(open_line(&mut issuer_side, &up).is_err());
}

#[test]
fn an_all_zero_pairing_secret_is_refused() {
    let iss = issuer();
    let (_hs, _msg1, line) = start(NONCE).expect("start");
    let hello = parse_hello(&line).expect("v2").expect("hello");
    assert!(matches!(
        respond(&hello, &iss.public_hex(), &[0u8; 32], |t| iss.sign_transcript(t)),
        Err(PqPairError::Crypto(_))
    ));
}
