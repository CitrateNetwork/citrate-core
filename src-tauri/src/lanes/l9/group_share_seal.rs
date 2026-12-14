//! L9-WP19a (#1634, owner PQ at-rest rule): a file shared with a group, sealed to the members'
//! hybrid keys. The format, the seal and open logic and this device's share key. **Not wired
//! yet**: no command calls this module, and a group share is still added in the clear (version
//! 1) until every member's share key can be read from an authenticated source (see "What the
//! wiring needs" below).
//!
//! **Two versions.**
//!
//! ```text
//! version 1 (read only): the plain file bytes under the CID, no manifest. Written by every
//!                        release so far. Returned as it is ([`Opened::Plain`]).
//!
//! version 2 (every write from this module):
//!   object   = "CITRGSO\0" | 0x02 | CPS-1 value under the object key K
//!              CPS-1 AAD = "CITRGSO\0" | 0x02 | u16-be len | group id
//!   manifest = "CITRGSM\0" | 0x01 | u16-be len | group id | SHA-256(object) | u16-be n
//!              | n x { recipient id (32) | u32-be len | CPE-1 object holding K }
//!   recipient id = SHA-256("citrate.core.group-share.recipient.v1" | X-Wing public key)
//!   CPE-1 domain = { "CITRGSW\0", "citrate.core.group-share.wrap.v1" }
//!   CPE-1 AAD    = "CITRGSM\0" | 0x01 | u16-be len | group id | SHA-256(object) | recipient id
//! ```
//!
//! K is 32 random bytes, one per object. CPS-1 and CPE-1 are `citrate_pqc::sym` and
//! `citrate_pqc::envelope` (X-Wing = ML-KEM-768 + X25519, HKDF-SHA-256, AES-256-GCM), the same
//! primitives [`super::pqc_seal`] uses; nothing classical stands alone. A wrap is bound to its
//! group, its object and its recipient, so it cannot be moved to another manifest.
//!
//! **Migration is one way.** Every read accepts both versions. Every write here is version 2;
//! there is no function that writes version 1. [`reseal_for_members`] takes a version 1 or a
//! version 2 share and returns a version 2 share under a fresh key.
//!
//! **Membership.** A member added later gets a wrap from any member who can open
//! ([`add_recipient`]); the object does not change. When a member leaves, a member who can open
//! reseals for the remaining members ([`reseal_for_members`]): a new object under a new key.
//! What the removed member already fetched stays readable to them; that cannot be taken back.
//!
//! **Limits (stated, not hidden).** The manifest is not signed here: each wrap authenticates
//! itself to its recipient, and whoever carries the manifest must authenticate its sender. The
//! recipient ids and the count are public. The object's length is the file's length plus a
//! fixed overhead.
//!
//! **Secrets.** K lives only in zeroizing buffers and in `SymKey` (wiped on drop). The share
//! key's seed is read into zeroizing buffers and held as `HybridSecretKey` (wiped on drop).
//! Decapsulation and tag checks run inside citrate-pqc and its AEAD; this module branches only
//! on public bytes (magics, lengths, digests, recipient ids).
//!
//! **What the wiring needs.** Each member's X-Wing public key (1216 bytes) from a source that
//! binds it to the member's comms identity, and the current roster. Neither the comms member
//! daemon's roster nor the cluster daemon's device list carries such a key today.
//!
//! Rule 7: the data sources are the file being shared (sealing), the object and manifest bytes
//! (opening), the recipient public keys the caller passes in, and this device's share key in
//! the OS keyring (legacy `ai.citrate.core` service, [`KEY_ACCOUNT`]). No network here.
#![cfg_attr(not(test), allow(dead_code))]

use citrate_pqc::{envelope, kem, sym};
use rand::rngs::OsRng;
use rand::RngCore;
use sha2::{Digest, Sha256};
use zeroize::Zeroizing;

use super::pqc_seal::{take_part, SealDomain};
use crate::custody::Keyring;

/// The first 8 bytes of a version 2 shared object.
pub(crate) const OBJECT_MAGIC: &[u8; 8] = b"CITRGSO\0";
/// The first 8 bytes of a share manifest.
pub(crate) const MANIFEST_MAGIC: &[u8; 8] = b"CITRGSM\0";
/// The CPE-1 domain of a wrap (the object key sealed to one member).
pub(crate) const WRAP: SealDomain = SealDomain {
    magic: b"CITRGSW\0",
    hkdf_info: b"citrate.core.group-share.wrap.v1",
};
/// The sealed object format this module writes.
pub(crate) const OBJECT_V2: u8 = 2;
/// The manifest format this module writes.
pub(crate) const MANIFEST_V1: u8 = 1;
/// The most members one manifest names.
pub(crate) const MAX_RECIPIENTS: usize = 512;
/// The longest group id, in bytes.
pub(crate) const MAX_GROUP_LEN: usize = 256;
/// The keyring account holding this device's share key.
pub const KEY_ACCOUNT: &str = "group-share-key-v1";

const RECIPIENT_LABEL: &[u8] = b"citrate.core.group-share.recipient.v1";
const OBJECT_HEAD: usize = 8 + 1;
const ID_LEN: usize = 32;
const KEY_LEN: usize = 32;
const KEY_MAGIC: &[u8; 4] = b"GSK1";

/// Why a share was not sealed or did not open. No variant carries key or file bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ShareRefusal {
    /// No member key was given.
    NoRecipients,
    /// More than [`MAX_RECIPIENTS`] members.
    TooManyRecipients,
    /// The group id is empty or too long.
    BadGroup,
    /// A member key is not a valid X-Wing public key.
    BadKey,
    /// A sealed object came without its manifest.
    NoManifest,
    /// The manifest is not one this build reads.
    Malformed,
    /// The manifest is for another group.
    WrongGroup,
    /// The manifest is for another object.
    WrongObject,
    /// This key has no wrap in the manifest.
    NotARecipient,
    /// A wrap or the object did not authenticate.
    DoesNotOpen,
    /// The keychain is unreachable or its record is malformed.
    Keychain,
    /// Sealing failed (the random source or the cipher).
    Seal,
}

impl ShareRefusal {
    /// A plain sentence for the member.
    pub(crate) fn message(&self) -> &'static str {
        match self {
            ShareRefusal::NoRecipients => "no member key was given, so the file was not sealed",
            ShareRefusal::TooManyRecipients => "this group has too many members for one share",
            ShareRefusal::BadGroup => "the group id is not valid",
            ShareRefusal::BadKey => "a member's share key is not valid",
            ShareRefusal::NoManifest => "this shared file is sealed and its key list is missing",
            ShareRefusal::Malformed => "this shared file's key list cannot be read",
            ShareRefusal::WrongGroup => "this key list belongs to another group",
            ShareRefusal::WrongObject => "this key list belongs to another file",
            ShareRefusal::NotARecipient => "this shared file was not sealed to this device",
            ShareRefusal::DoesNotOpen => {
                "this shared file does not open (it was changed or damaged)"
            }
            ShareRefusal::Keychain => "the keychain is not reachable, so shared files stay closed",
            ShareRefusal::Seal => "the file could not be sealed",
        }
    }
}

/// A version 2 share: the object for the store and the manifest that travels with its CID.
pub(crate) struct SealedShare {
    pub object: Vec<u8>,
    pub manifest: Vec<u8>,
}

/// What opening a share gave.
pub(crate) enum Opened {
    /// A version 1 share: the object bytes are the file, as they are.
    Plain,
    /// A version 2 share: the file.
    Sealed(Zeroizing<Vec<u8>>),
}

/// Whether `object` is a version 2 sealed share.
pub(crate) fn is_sealed(object: &[u8]) -> bool {
    object.len() >= OBJECT_HEAD && &object[..8] == OBJECT_MAGIC && object[8] == OBJECT_V2
}

/// The public name of a member key inside a manifest.
pub(crate) fn recipient_id(public_key: &[u8]) -> [u8; ID_LEN] {
    let mut h = Sha256::new();
    h.update(RECIPIENT_LABEL);
    h.update(public_key);
    h.finalize().into()
}

fn check_group(group: &str) -> Result<&[u8], ShareRefusal> {
    let g = group.as_bytes();
    if g.is_empty() || g.len() > MAX_GROUP_LEN {
        return Err(ShareRefusal::BadGroup);
    }
    Ok(g)
}

fn framed(magic: &[u8; 8], version: u8, group: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + 1 + 2 + group.len() + 2 * ID_LEN);
    out.extend_from_slice(magic);
    out.push(version);
    out.extend_from_slice(&(group.len() as u16).to_be_bytes());
    out.extend_from_slice(group);
    out
}

fn object_aad(group: &[u8]) -> Vec<u8> {
    framed(OBJECT_MAGIC, OBJECT_V2, group)
}

fn wrap_aad(group: &[u8], digest: &[u8; ID_LEN], id: &[u8; ID_LEN]) -> Vec<u8> {
    let mut a = framed(MANIFEST_MAGIC, MANIFEST_V1, group);
    a.extend_from_slice(digest);
    a.extend_from_slice(id);
    a
}

fn wrap_domain() -> envelope::Domain {
    envelope::Domain {
        magic: *WRAP.magic,
        hkdf_info: WRAP.hkdf_info,
    }
}

fn wrap_for(
    key: &[u8; KEY_LEN],
    group: &[u8],
    digest: &[u8; ID_LEN],
    pk: &kem::HybridPublicKey,
) -> Result<([u8; ID_LEN], Vec<u8>), ShareRefusal> {
    let id = recipient_id(pk.as_bytes());
    let ct = envelope::seal(pk, &wrap_domain(), &wrap_aad(group, digest, &id), key)
        .map_err(|_| ShareRefusal::Seal)?;
    Ok((id, ct))
}

fn put_entry(out: &mut Vec<u8>, id: &[u8; ID_LEN], ct: &[u8]) {
    out.extend_from_slice(id);
    out.extend_from_slice(&(ct.len() as u32).to_be_bytes());
    out.extend_from_slice(ct);
}

/// A manifest, read. Borrowed from the manifest bytes.
struct Manifest<'m> {
    group: &'m [u8],
    digest: [u8; ID_LEN],
    /// Where the entry count sits, for [`add_recipient`].
    count_at: usize,
    entries: Vec<([u8; ID_LEN], &'m [u8])>,
}

fn parse(manifest: &[u8]) -> Result<Manifest<'_>, ShareRefusal> {
    let bad = ShareRefusal::Malformed;
    if manifest.len() < 8 + 1 + 2 || &manifest[..8] != MANIFEST_MAGIC || manifest[8] != MANIFEST_V1
    {
        return Err(bad);
    }
    let mut i = 9;
    let u16_at = |i: usize| -> Option<usize> {
        let b = manifest.get(i..i + 2)?;
        Some(u16::from_be_bytes([b[0], b[1]]) as usize)
    };
    let glen = u16_at(i).ok_or(bad)?;
    i += 2;
    if glen == 0 || glen > MAX_GROUP_LEN {
        return Err(bad);
    }
    let group = manifest.get(i..i + glen).ok_or(bad)?;
    i += glen;
    let mut digest = [0u8; ID_LEN];
    digest.copy_from_slice(manifest.get(i..i + ID_LEN).ok_or(bad)?);
    i += ID_LEN;
    let count_at = i;
    let n = u16_at(i).ok_or(bad)?;
    i += 2;
    if n == 0 || n > MAX_RECIPIENTS {
        return Err(bad);
    }
    let mut entries = Vec::with_capacity(n);
    for _ in 0..n {
        let mut id = [0u8; ID_LEN];
        id.copy_from_slice(manifest.get(i..i + ID_LEN).ok_or(bad)?);
        i += ID_LEN;
        let ct = take_part(manifest, &mut i).ok_or(bad)?;
        if entries.iter().any(|(seen, _)| *seen == id) {
            return Err(bad);
        }
        entries.push((id, ct));
    }
    if i != manifest.len() {
        return Err(bad);
    }
    Ok(Manifest {
        group,
        digest,
        count_at,
        entries,
    })
}

/// The recipient ids a manifest names, in order.
pub(crate) fn manifest_recipients(manifest: &[u8]) -> Result<Vec<[u8; ID_LEN]>, ShareRefusal> {
    Ok(parse(manifest)?.entries.iter().map(|(id, _)| *id).collect())
}

/// Seal `plain` for `group` to every key in `recipients` (X-Wing public keys, 1216 bytes each;
/// a key listed twice is one recipient). Always version 2.
pub(crate) fn seal_for_members(
    group: &str,
    plain: &[u8],
    recipients: &[Vec<u8>],
) -> Result<SealedShare, ShareRefusal> {
    let group = check_group(group)?;
    let mut keys: Vec<([u8; ID_LEN], kem::HybridPublicKey)> = Vec::new();
    for raw in recipients {
        let id = recipient_id(raw);
        if keys.iter().any(|(seen, _)| *seen == id) {
            continue;
        }
        let pk = kem::HybridPublicKey::from_bytes(raw).map_err(|_| ShareRefusal::BadKey)?;
        keys.push((id, pk));
    }
    if keys.is_empty() {
        return Err(ShareRefusal::NoRecipients);
    }
    if keys.len() > MAX_RECIPIENTS {
        return Err(ShareRefusal::TooManyRecipients);
    }
    let mut key = Zeroizing::new([0u8; KEY_LEN]);
    OsRng
        .try_fill_bytes(&mut key[..])
        .map_err(|_| ShareRefusal::Seal)?;
    let sym_key = sym::SymKey::from_bytes(&key[..]).map_err(|_| ShareRefusal::Seal)?;
    let mut object = Vec::with_capacity(OBJECT_HEAD + sym::CPS1_MIN_LEN + plain.len());
    object.extend_from_slice(OBJECT_MAGIC);
    object.push(OBJECT_V2);
    object.extend_from_slice(
        &sym::seal_value(&sym_key, &object_aad(group), plain).map_err(|_| ShareRefusal::Seal)?,
    );
    let digest: [u8; ID_LEN] = Sha256::digest(&object).into();
    let mut manifest = framed(MANIFEST_MAGIC, MANIFEST_V1, group);
    manifest.extend_from_slice(&digest);
    manifest.extend_from_slice(&(keys.len() as u16).to_be_bytes());
    for (_, pk) in &keys {
        let (id, ct) = wrap_for(&key, group, &digest, pk)?;
        put_entry(&mut manifest, &id, &ct);
    }
    Ok(SealedShare { object, manifest })
}

/// The object key from `sk`'s wrap, after checking the manifest is this group's and this
/// object's.
fn unwrap_key(
    sk: &kem::HybridSecretKey,
    group: &[u8],
    object: &[u8],
    manifest: &[u8],
) -> Result<Zeroizing<[u8; KEY_LEN]>, ShareRefusal> {
    let m = parse(manifest)?;
    if m.group != group {
        return Err(ShareRefusal::WrongGroup);
    }
    let digest: [u8; ID_LEN] = Sha256::digest(object).into();
    if m.digest != digest {
        return Err(ShareRefusal::WrongObject);
    }
    let me = recipient_id(sk.public_key().as_bytes());
    let (_, ct) = m
        .entries
        .iter()
        .find(|(id, _)| *id == me)
        .ok_or(ShareRefusal::NotARecipient)?;
    let opened = envelope::open(sk, &wrap_domain(), &wrap_aad(group, &digest, &me), ct)
        .map_err(|_| ShareRefusal::DoesNotOpen)?;
    if opened.len() != KEY_LEN {
        return Err(ShareRefusal::DoesNotOpen);
    }
    let mut key = Zeroizing::new([0u8; KEY_LEN]);
    key.copy_from_slice(&opened);
    Ok(key)
}

/// Open a share with `sk`. A version 1 (plain) object is [`Opened::Plain`] whatever comes with
/// it; a version 2 object needs its manifest and a wrap for `sk`.
pub(crate) fn open_share(
    sk: &kem::HybridSecretKey,
    group: &str,
    object: &[u8],
    manifest: Option<&[u8]>,
) -> Result<Opened, ShareRefusal> {
    if !is_sealed(object) {
        return Ok(Opened::Plain);
    }
    let group = check_group(group)?;
    let manifest = manifest.ok_or(ShareRefusal::NoManifest)?;
    let key = unwrap_key(sk, group, object, manifest)?;
    let sym_key = sym::SymKey::from_bytes(&key[..]).map_err(|_| ShareRefusal::DoesNotOpen)?;
    sym::open_value(&sym_key, &object_aad(group), &object[OBJECT_HEAD..])
        .map(Opened::Sealed)
        .map_err(|_| ShareRefusal::DoesNotOpen)
}

/// A member who can open adds a wrap for `new_public_key` (a member who joined later). Returns
/// the new manifest; the object is unchanged. A key already named returns the manifest as it is.
pub(crate) fn add_recipient(
    sk: &kem::HybridSecretKey,
    group: &str,
    object: &[u8],
    manifest: &[u8],
    new_public_key: &[u8],
) -> Result<Vec<u8>, ShareRefusal> {
    let group = check_group(group)?;
    let key = unwrap_key(sk, group, object, manifest)?;
    let m = parse(manifest)?;
    let pk = kem::HybridPublicKey::from_bytes(new_public_key).map_err(|_| ShareRefusal::BadKey)?;
    let id = recipient_id(pk.as_bytes());
    if m.entries.iter().any(|(seen, _)| *seen == id) {
        return Ok(manifest.to_vec());
    }
    if m.entries.len() >= MAX_RECIPIENTS {
        return Err(ShareRefusal::TooManyRecipients);
    }
    let (id, ct) = wrap_for(&key, group, &m.digest, &pk)?;
    let mut out = manifest.to_vec();
    let n = (m.entries.len() + 1) as u16;
    out[m.count_at..m.count_at + 2].copy_from_slice(&n.to_be_bytes());
    put_entry(&mut out, &id, &ct);
    Ok(out)
}

/// The next write of a share: open it (version 1 or 2) and seal it again for `recipients` under
/// a fresh key. Moves a version 1 share to version 2, and re-keys a version 2 share when the
/// membership changed. Never writes version 1.
pub(crate) fn reseal_for_members(
    sk: &kem::HybridSecretKey,
    group: &str,
    object: &[u8],
    manifest: Option<&[u8]>,
    recipients: &[Vec<u8>],
) -> Result<SealedShare, ShareRefusal> {
    match open_share(sk, group, object, manifest)? {
        Opened::Plain => seal_for_members(group, object, recipients),
        Opened::Sealed(plain) => seal_for_members(group, &plain, recipients),
    }
}

// ------------------------------------------------------------- this device's share key

/// Serializes the first-use mint, as `ipfs_seal` does: two callers on a fresh install must not
/// each mint a key.
static MINT_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn read_seed(keyring: &dyn Keyring) -> Result<Option<Zeroizing<[u8; KEY_LEN]>>, ShareRefusal> {
    let Some(raw) = keyring
        .get(KEY_ACCOUNT)
        .map_err(|_| ShareRefusal::Keychain)?
        .map(Zeroizing::new)
    else {
        return Ok(None);
    };
    if raw.len() != 4 + KEY_LEN || &raw[..4] != KEY_MAGIC {
        return Err(ShareRefusal::Keychain);
    }
    let mut seed = Zeroizing::new([0u8; KEY_LEN]);
    seed.copy_from_slice(&raw[4..]);
    Ok(Some(seed))
}

/// This device's share secret key, or `None` when none was minted. Never mints.
pub(crate) fn own_secret_key(
    keyring: &dyn Keyring,
) -> Result<Option<kem::HybridSecretKey>, ShareRefusal> {
    Ok(read_seed(keyring)?.map(|seed| kem::from_seed(&seed).0))
}

/// This device's share public key (X-Wing, 1216 bytes), minted on first use: what the other
/// members seal to.
pub(crate) fn own_public_key(keyring: &dyn Keyring) -> Result<Vec<u8>, ShareRefusal> {
    let public = |seed: &Zeroizing<[u8; KEY_LEN]>| kem::from_seed(seed).1.as_bytes().to_vec();
    if let Some(seed) = read_seed(keyring)? {
        return Ok(public(&seed));
    }
    let _one_minter = MINT_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(seed) = read_seed(keyring)? {
        return Ok(public(&seed));
    }
    let mut record = Zeroizing::new(Vec::with_capacity(4 + KEY_LEN));
    record.extend_from_slice(KEY_MAGIC);
    let mut seed = Zeroizing::new([0u8; KEY_LEN]);
    OsRng
        .try_fill_bytes(&mut seed[..])
        .map_err(|_| ShareRefusal::Keychain)?;
    record.extend_from_slice(&seed[..]);
    keyring
        .set(KEY_ACCOUNT, &record)
        .map_err(|_| ShareRefusal::Keychain)?;
    // Re-read: publish only the key the keychain actually holds.
    let stored = read_seed(keyring)?.ok_or(ShareRefusal::Keychain)?;
    Ok(public(&stored))
}

/// [`open_share`] with this device's share key. A version 1 share needs no key; a version 2
/// share on a device with no share key is [`ShareRefusal::NotARecipient`]. Never mints.
pub(crate) fn open_share_here(
    keyring: &dyn Keyring,
    group: &str,
    object: &[u8],
    manifest: Option<&[u8]>,
) -> Result<Opened, ShareRefusal> {
    if !is_sealed(object) {
        return Ok(Opened::Plain);
    }
    let sk = own_secret_key(keyring)?.ok_or(ShareRefusal::NotARecipient)?;
    open_share(&sk, group, object, manifest)
}
