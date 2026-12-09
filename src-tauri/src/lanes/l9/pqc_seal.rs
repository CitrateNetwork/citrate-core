//! L9-WP14: the one sealed-domain implementation in Core (AR-E15.4, E15.7; ADR-2026-11-27
//! nist-crypto-profile, P-ENV). Every device-sealed store that used `hermes_history::seal_in`
//! (Hermes history, FL datasets, group chat history, media intake) seals through here.
//!
//! **Two file versions, one header.**
//!
//! ```text
//! file = domain MAGIC (8) | version (1) | key generation (u32-be) | body
//! AAD  = MAGIC | version | generation | "|" | file name stem
//!
//! version 1 (read only, written by 0.5.4 .. 0.5.9):
//!   body = u32-be-length-prefixed { kem_ct, wrapped_dek, payload }
//!   kem_ct      = ML-KEM-768 (FIPS 203) encapsulation to the generation's key
//!   KEK         = HKDF-SHA256(ML-KEM shared secret, info = domain hkdf_info)
//!   wrapped_dek = nonce || AES-256-GCM(KEK, AAD, DEK); payload = nonce || AES-256-GCM(DEK, AAD, pt)
//!
//! version 2 (written from 0.6.0):
//!   body = one CPE-1 object (`citrate_pqc::envelope`, X-Wing = ML-KEM-768 + X25519), CPE-1
//!          domain = { this domain's MAGIC, this domain's hkdf_info }, caller AAD = the AAD above
//! ```
//!
//! The version byte is inside the AAD of both formats, so a v2 file relabelled as v1 (or the
//! reverse) does not open. Within v2, CPE-1 also binds its own header (identifier, algorithms,
//! domain magic) as the KEK salt and in both AEAD calls.
//!
//! **Keys: no keyring change.** The keyring record (`HHK1`: generation + 64-byte FIPS 203
//! ML-KEM-768 seed d || z, and the previous generation while an erase finishes) is unchanged. The
//! generation's X-Wing secret key (its 32-byte seed) is derived from that 64-byte seed:
//! `HKDF-SHA256(salt = none, ikm = seed, info = "citrate.core.pqc-seal.x-wing-seed.v2")`. So a
//! rotation (a new random seed) rotates both keys at once, old records keep working, and the
//! Windows credential size is untouched. The ML-KEM key stays only to read version 1 files.
//!
//! **Migration.** Every read accepts both versions; every write is version 2, so a file moves to
//! CPE-1 the next time its store writes it (a save, a setting, or the reseal step of an erase).
//! `CITRATE_SEAL_WRITE_V1=1` writes version 1 again, for one release, as the rollback path (an
//! older build cannot open version 2 files).
//!
//! Rule 7: the data source of every caller is its own folder of sealed files, opened with the key
//! in the OS keyring. Nothing here touches the network or the webview.
use aes_gcm::aead::{Aead, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Key, Nonce};
use citrate_pqc::{envelope, kem};
use hkdf::Hkdf;
use ml_kem::kem::{Decapsulate, Encapsulate};
use ml_kem::{KemCore, MlKem768, B32};
use rand::rngs::OsRng;
use rand::RngCore;
use sha2::Sha256;
use zeroize::{Zeroize, Zeroizing};

/// One sealed store: the 8-byte magic every file starts with and the HKDF label of its KEK
/// (version 1) and of its CPE-1 domain (version 2). Every store has its own of both.
pub(crate) struct SealDomain {
    pub magic: &'static [u8; 8],
    pub hkdf_info: &'static [u8],
}

// ------------------------------------------------------------ the domains, in one place
// Every Core store sealed through this module is named here, so no two share a magic or a label
// (citrate-pqc docs/FORMATS.md, "Domains"; pqc_seal_tests::domains_are_unique).

/// Hermes chat history (`hermes_history`).
pub(crate) const HERMES_HISTORY: SealDomain = SealDomain {
    magic: b"CITRHHS\0",
    hkdf_info: b"citrate.core.hermes-history.kek.v1",
};
/// FL datasets (`fl_datasets`).
pub(crate) const FL_DATASETS: SealDomain = SealDomain {
    magic: b"CITRDSS\0",
    hkdf_info: b"citrate.core.fl-datasets.kek.v1",
};
/// Group chat history (`lanes::l4::groups_history`).
pub(crate) const GROUPS_HISTORY: SealDomain = SealDomain {
    magic: b"CITRGHS\0",
    hkdf_info: b"citrate.core.groups-history.kek.v1",
};
/// Media intake records (`lanes::l4::media_intake`).
pub(crate) const MEDIA_INTAKE: SealDomain = SealDomain {
    magic: b"CITRMED\0",
    hkdf_info: b"citrate.core.media.kek.v1",
};
/// The TOK1B membership seed (`membership_stark`, B21): the 32 bytes the STARK membership secret,
/// identity commitment and nullifiers derive from.
pub(crate) const MEMBER_SEED: SealDomain = SealDomain {
    magic: b"CITRMSD\0",
    hkdf_info: b"citrate.core.member-seed.kek.v1",
};
/// The member's post-quantum account key (`pq_member_account`, owner round 8 item 5): the 32-byte
/// ML-DSA-65 seed of the hybrid PQAccount's signer.
pub(crate) const MEMBER_PQ_KEY: SealDomain = SealDomain {
    magic: b"CITRMPK\0",
    hkdf_info: b"citrate.core.member-pq-key.kek.v1",
};
/// FL work settings (`fl_work`, own `FLW1` key record).
pub(crate) const FL_WORK: SealDomain = SealDomain {
    magic: b"CITRFLW\0",
    hkdf_info: b"citrate.core.fl-work.kek.v1",
};
/// Every domain above.
#[cfg(test)]
pub(crate) const DOMAINS: [&SealDomain; 7] = [
    &HERMES_HISTORY,
    &FL_DATASETS,
    &GROUPS_HISTORY,
    &MEDIA_INTAKE,
    &MEMBER_SEED,
    &MEMBER_PQ_KEY,
    &FL_WORK,
];

/// The version 1 envelope (ML-KEM-768); read only unless the rollback flag is set.
pub(crate) const V1: u8 = 1;
/// The version 2 envelope (CPE-1, X-Wing).
pub(crate) const V2: u8 = 2;
pub(crate) const HEADER_LEN: usize = 8 + 1 + 4;
const NONCE_LEN: usize = 12;
const DEK_LEN: usize = 32;
pub(crate) const SEED_LEN: usize = 64;
/// The rollback switch: `1` writes version 1 files again.
pub(crate) const WRITE_V1_ENV: &str = "CITRATE_SEAL_WRITE_V1";
/// The HKDF label deriving a generation's X-Wing seed from its 64-byte seed.
const XWING_SEED_INFO: &[u8] = b"citrate.core.pqc-seal.x-wing-seed.v2";
/// Keyring record magic and the record lengths (one key, or one key and the previous one).
pub(crate) const KEY_MAGIC: &[u8; 4] = b"HHK1";
pub(crate) const KEY_ONE_LEN: usize = 4 + 4 + SEED_LEN + 1;
pub(crate) const KEY_TWO_LEN: usize = KEY_ONE_LEN + 4 + SEED_LEN;

/// One generation of a store's key: the ML-KEM-768 seed.
pub(crate) struct KeyGen {
    pub(crate) gen: u32,
    pub(crate) seed: Zeroizing<[u8; SEED_LEN]>,
}

impl KeyGen {
    pub(crate) fn mint(gen: u32) -> Self {
        let mut seed = Zeroizing::new([0u8; SEED_LEN]);
        OsRng.fill_bytes(&mut seed[..]);
        KeyGen { gen, seed }
    }

    fn pair(
        &self,
    ) -> (
        ml_kem::kem::DecapsulationKey<ml_kem::MlKem768Params>,
        ml_kem::kem::EncapsulationKey<ml_kem::MlKem768Params>,
    ) {
        // SEED_LEN is 64: two 32-byte halves (no .expect on a production line, Rule 8 ratchet).
        let mut d = B32::default();
        d.copy_from_slice(&self.seed[..32]);
        let mut z = B32::default();
        z.copy_from_slice(&self.seed[32..]);
        MlKem768::generate_deterministic(&d, &z)
    }

    /// This generation's X-Wing key pair (version 2), derived from the seed.
    fn xwing(&self) -> (kem::HybridSecretKey, kem::HybridPublicKey) {
        let mut xseed = Zeroizing::new([0u8; 32]);
        Hkdf::<Sha256>::new(None, &self.seed[..])
            .expand(XWING_SEED_INFO, &mut xseed[..])
            .expect("32 bytes is a valid HKDF-SHA256 output length");
        kem::from_seed(&xseed)
    }

    /// Tests only: this generation's X-Wing public key (pins the seed derivation).
    #[cfg(test)]
    pub(crate) fn xwing_public_key(&self) -> [u8; kem::PUBLIC_KEY_LEN] {
        *self.xwing().1.as_bytes()
    }
}

/// The keyring record: the current key, and the previous one while an erase is finishing.
pub(crate) struct KeySet {
    pub(crate) cur: KeyGen,
    pub(crate) prev: Option<KeyGen>,
}

impl KeySet {
    pub(crate) fn encode(&self) -> Zeroizing<Vec<u8>> {
        let mut out = Zeroizing::new(Vec::with_capacity(KEY_TWO_LEN));
        out.extend_from_slice(KEY_MAGIC);
        out.extend_from_slice(&self.cur.gen.to_be_bytes());
        out.extend_from_slice(&self.cur.seed[..]);
        match &self.prev {
            None => out.push(0),
            Some(p) => {
                out.push(1);
                out.extend_from_slice(&p.gen.to_be_bytes());
                out.extend_from_slice(&p.seed[..]);
            }
        }
        out
    }

    pub(crate) fn decode(b: &[u8]) -> Result<Self, String> {
        let bad = || "the history key in the keychain is malformed".to_string();
        if (b.len() != KEY_ONE_LEN && b.len() != KEY_TWO_LEN) || &b[..4] != KEY_MAGIC {
            return Err(bad());
        }
        let gen_at = |i: usize| u32::from_be_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
        let seed_at = |i: usize| {
            let mut s = Zeroizing::new([0u8; SEED_LEN]);
            s.copy_from_slice(&b[i..i + SEED_LEN]);
            s
        };
        let cur = KeyGen {
            gen: gen_at(4),
            seed: seed_at(8),
        };
        let flag = b[8 + SEED_LEN];
        let prev = match (flag, b.len()) {
            (0, KEY_ONE_LEN) => None,
            (1, KEY_TWO_LEN) => Some(KeyGen {
                gen: gen_at(KEY_ONE_LEN),
                seed: seed_at(KEY_ONE_LEN + 4),
            }),
            _ => return Err(bad()),
        };
        Ok(KeySet { cur, prev })
    }

    fn by_gen(&self, gen: u32) -> Option<&KeyGen> {
        if self.cur.gen == gen {
            return Some(&self.cur);
        }
        self.prev.as_ref().filter(|p| p.gen == gen)
    }
}

// ------------------------------------------------------------------- shared framing

/// Whether the rollback switch asks for version 1 writes (`Some("1")` only).
pub(crate) fn write_v1_from(value: Option<&str>) -> bool {
    value.map(str::trim) == Some("1")
}

fn write_version() -> u8 {
    if write_v1_from(std::env::var(WRITE_V1_ENV).ok().as_deref()) {
        V1
    } else {
        V2
    }
}

fn header(magic: &[u8; 8], version: u8, gen: u32) -> Vec<u8> {
    let mut h = Vec::with_capacity(HEADER_LEN);
    h.extend_from_slice(magic);
    h.push(version);
    h.extend_from_slice(&gen.to_be_bytes());
    h
}

fn aad(head: &[u8], stem: &str) -> Vec<u8> {
    let mut a = head.to_vec();
    a.push(b'|');
    a.extend_from_slice(stem.as_bytes());
    a
}

fn cpe1_domain(dom: &SealDomain) -> envelope::Domain {
    envelope::Domain {
        magic: *dom.magic,
        hkdf_info: dom.hkdf_info,
    }
}

/// Seal `plaintext` as the file `stem` under `key`, in `dom`'s format: version 2 unless the
/// rollback switch is set.
pub(crate) fn seal_in(
    dom: &SealDomain,
    key: &KeyGen,
    stem: &str,
    plaintext: &[u8],
) -> Result<Vec<u8>, String> {
    seal_version(dom, key, stem, plaintext, write_version())
}

/// [`seal_in`] with the version chosen by the caller (tests and the rollback switch).
pub(crate) fn seal_version(
    dom: &SealDomain,
    key: &KeyGen,
    stem: &str,
    plaintext: &[u8],
    version: u8,
) -> Result<Vec<u8>, String> {
    let head = header(dom.magic, version, key.gen);
    let aad = aad(&head, stem);
    let body = match version {
        V1 => seal_v1(dom, key, &aad, plaintext)?,
        V2 => {
            let (_, pk) = key.xwing();
            envelope::seal(&pk, &cpe1_domain(dom), &aad, plaintext)
                .map_err(|_| "the history could not be sealed".to_string())?
        }
        _ => return Err("unknown seal format version".to_string()),
    };
    let mut out = head;
    out.extend_from_slice(&body);
    Ok(out)
}

/// The key generation a sealed file of `dom` names, or `None` when it is not one of its files
/// (another magic, or a version this build does not read).
pub(crate) fn file_gen_in(dom: &SealDomain, bytes: &[u8]) -> Option<u32> {
    if bytes.len() < HEADER_LEN || &bytes[..8] != dom.magic || !matches!(bytes[8], V1 | V2) {
        return None;
    }
    Some(u32::from_be_bytes([
        bytes[9], bytes[10], bytes[11], bytes[12],
    ]))
}

/// Open the file `stem` of `dom`, either version. `None` for any failure: wrong key, wrong name,
/// another domain, or a changed byte.
pub(crate) fn open_in(
    dom: &SealDomain,
    keys: &KeySet,
    stem: &str,
    bytes: &[u8],
) -> Option<Zeroizing<Vec<u8>>> {
    let key = keys.by_gen(file_gen_in(dom, bytes)?)?;
    let head = &bytes[..HEADER_LEN];
    let aad = aad(head, stem);
    let body = &bytes[HEADER_LEN..];
    match bytes[8] {
        V1 => open_v1(dom, key, &aad, body),
        V2 => {
            let (sk, _) = key.xwing();
            envelope::open(&sk, &cpe1_domain(dom), &aad, body).ok()
        }
        _ => None,
    }
}

// ------------------------------------------------- version 1 (homestead-crypto envelope)

fn aead_seal(key: &[u8; 32], aad: &[u8], plaintext: &[u8]) -> Result<Vec<u8>, String> {
    let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(key));
    let mut nonce = [0u8; NONCE_LEN];
    OsRng.fill_bytes(&mut nonce);
    let ct = cipher
        .encrypt(
            Nonce::from_slice(&nonce),
            Payload {
                msg: plaintext,
                aad,
            },
        )
        .map_err(|_| "the history could not be sealed".to_string())?;
    let mut out = Vec::with_capacity(NONCE_LEN + ct.len());
    out.extend_from_slice(&nonce);
    out.extend_from_slice(&ct);
    Ok(out)
}

fn aead_open(key: &[u8; 32], aad: &[u8], blob: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
    if blob.len() < NONCE_LEN {
        return None;
    }
    let (nonce, ct) = blob.split_at(NONCE_LEN);
    let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(key));
    cipher
        .decrypt(Nonce::from_slice(nonce), Payload { msg: ct, aad })
        .ok()
        .map(Zeroizing::new)
}

fn kek_from_shared(info: &[u8], ss: &[u8]) -> Zeroizing<[u8; 32]> {
    let hk = Hkdf::<Sha256>::new(None, ss);
    let mut kek = Zeroizing::new([0u8; 32]);
    hk.expand(info, &mut kek[..])
        .expect("32 bytes is a valid HKDF-SHA256 output length");
    kek
}

fn put_part(out: &mut Vec<u8>, part: &[u8]) {
    out.extend_from_slice(&(part.len() as u32).to_be_bytes());
    out.extend_from_slice(part);
}

pub(crate) fn take_part<'b>(b: &'b [u8], i: &mut usize) -> Option<&'b [u8]> {
    let len = b.get(*i..*i + 4)?;
    let n = u32::from_be_bytes([len[0], len[1], len[2], len[3]]) as usize;
    *i += 4;
    let part = b.get(*i..i.checked_add(n)?)?;
    *i += n;
    Some(part)
}

fn seal_v1(
    dom: &SealDomain,
    key: &KeyGen,
    aad: &[u8],
    plaintext: &[u8],
) -> Result<Vec<u8>, String> {
    let (_, ek) = key.pair();
    let (kem_ct, shared) = ek
        .encapsulate(&mut OsRng)
        .map_err(|_| "the history could not be sealed".to_string())?;
    let kek = kek_from_shared(dom.hkdf_info, shared.as_slice());
    let mut dek = Zeroizing::new([0u8; DEK_LEN]);
    OsRng.fill_bytes(&mut dek[..]);
    let payload = aead_seal(&dek, aad, plaintext)?;
    let wrapped = aead_seal(&kek, aad, &dek[..])?;
    let mut out = Vec::new();
    put_part(&mut out, kem_ct.as_slice());
    put_part(&mut out, &wrapped);
    put_part(&mut out, &payload);
    Ok(out)
}

fn open_v1(dom: &SealDomain, key: &KeyGen, aad: &[u8], body: &[u8]) -> Option<Zeroizing<Vec<u8>>> {
    let mut i = 0;
    let kem_ct = take_part(body, &mut i)?;
    let wrapped = take_part(body, &mut i)?;
    let payload = take_part(body, &mut i)?;
    if i != body.len() {
        return None;
    }
    let ct = ml_kem::Ciphertext::<MlKem768>::try_from(kem_ct).ok()?;
    let (dk, _) = key.pair();
    let shared = dk.decapsulate(&ct).ok()?;
    let kek = kek_from_shared(dom.hkdf_info, shared.as_slice());
    let mut dek_vec = aead_open(&kek, aad, wrapped)?;
    if dek_vec.len() != DEK_LEN {
        dek_vec.zeroize();
        return None;
    }
    let mut dek = Zeroizing::new([0u8; DEK_LEN]);
    dek.copy_from_slice(&dek_vec);
    aead_open(&dek, aad, payload)
}
