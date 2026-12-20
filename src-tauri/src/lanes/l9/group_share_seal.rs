//! L9-WP19a (#1634, owner PQ at-rest rule): a file shared with a group, sealed to the members'
//! hybrid keys. The format, the seal and open logic and this device's share key. **Not wired
//! yet**: no command calls this module, and a group share is still added in the clear (version
//! 1) until every member's share key can be read from an authenticated source (see "What the
//! wiring needs" below).
//!
//! **Two versions.**
//!
//! ```text
//! version 1 (read only): the plain file bytes under the CID, no key list. Written by every
//!                        release so far. Read only when the caller says a version 1 share is
//!                        what it expects for this CID ([`Carrier::ClearV1`]).
//!
//! version 2 (every write from this module):
//!   object   = "CITRGSO\0" | 0x02 | commitment (32) | CPS-1 value under the object key K
//!              object AAD = "CITRGSO\0" | 0x02 | u16-be 32 | group id (32 bytes)
//!              commitment = HMAC-SHA-256(K, "citrate.core.group-share.commit.v1" | object AAD)
//!              CPS-1 AAD  = object AAD | commitment
//!   manifest = "CITRGSM\0" | 0x01 | u16-be 32 | group id | SHA-256(object) | u16-be n
//!              | n x { recipient id (32) | u32-be len | CPE-1 object holding K }
//!   recipient id = SHA-256("citrate.core.group-share.recipient.v1" | X-Wing public key)
//!   list digest  = SHA-256("citrate.core.group-share.recipients.v1" | u16-be n | n x id)
//!   CPE-1 domain = { "CITRGSW\0", "citrate.core.group-share.wrap.v1" }
//!   CPE-1 AAD    = "CITRGSM\0" | 0x01 | u16-be 32 | group id | SHA-256(object) | list digest
//!                  | recipient id
//! ```
//!
//! K is 32 random bytes, one per object. CPS-1 and CPE-1 are `citrate_pqc::sym` and
//! `citrate_pqc::envelope` (X-Wing = ML-KEM-768 + X25519, HKDF-SHA-256, AES-256-GCM), the same
//! primitives [`super::pqc_seal`] uses; nothing classical stands alone.
//!
//! **What an open guarantees.**
//!
//! - *One object, one file.* The object carries a commitment to K, inside the bytes the
//!   manifest's digest covers. After a wrap is opened the commitment is recomputed and compared
//!   in constant time before the cipher runs; a wrap holding any other key is refused. So one
//!   object and one manifest open to the same file for every member who can open them.
//! - *The reader fails closed.* Whether a share is sealed is the caller's statement
//!   ([`Carrier`]), never a guess from the object's first bytes. With a manifest, the object
//!   must be a version 2 object with the manifest's digest; anything else is an error. An
//!   object of an unknown version is an error. A clear read happens only under
//!   [`Carrier::ClearV1`], and even then bytes that start with the sealed object's magic are
//!   refused. (A clear version 1 file that starts with those 8 bytes cannot be read: stated.)
//! - *The recipient list is authenticated to every recipient.* Each wrap is bound to its
//!   group, its object, its recipient and the digest of the whole ordered list. A manifest with
//!   an entry dropped, added, changed or moved opens for nobody. [`verified_recipients`]
//!   returns the list only after this device's own wrap opened under it.
//! - *The group id is 32 bytes.* It is given as 64 hex characters, any case, with or without
//!   `0x`; everything is bound to the bytes.
//!
//! **Migration is one way.** Every write here is version 2; there is no function that writes
//! version 1. [`reseal_for_members`] takes a version 1 or a version 2 share and returns a
//! version 2 share under a fresh key.
//!
//! **Membership.** A member added later gets a wrap from any member who can open
//! ([`add_recipient`]). The object does not change, but because the list is bound into every
//! wrap, the member who adds writes a fresh wrap for every recipient: they must pass the
//! public keys of all current recipients, and those must be exactly the manifest's list. When
//! a member leaves, a member who can open reseals for the remaining members
//! ([`reseal_for_members`]): a new object under a new key. What the removed member already
//! fetched stays readable to them; that cannot be taken back.
//!
//! **Limits (stated, not hidden).** The manifest is not signed here. What the binding above
//! gives is: nobody without the object key can change the list unnoticed. A member who can
//! open holds the object key and can write another valid manifest for the same object (that
//! is what adding a member is), so whoever carries the manifest must still authenticate its
//! sender: a hard precondition of the wiring. The recipient ids and the count are public. The
//! object's length is the file's length plus a fixed overhead. A file is held in memory twice
//! while it is sealed.
//!
//! **Secrets.** K lives only in zeroizing buffers and in `SymKey` (wiped on drop). The share
//! key's seed is read into zeroizing buffers and held as `HybridSecretKey` (wiped on drop).
//! Decapsulation and tag checks run inside citrate-pqc and its AEAD; this module branches only
//! on public bytes (magics, lengths, digests, recipient ids).
//!
//! **What the wiring needs.** Each member's X-Wing public key (1216 bytes) from a source that
//! binds it to the member's comms identity, and the current roster. Neither the comms member
//! daemon's roster nor the cluster daemon's device list carries such a key today. The share
//! key is minted only by [`mint_own_key`] (no read mints), and sign-out must call
//! [`erase_own_key`]: that call is wiring and is not made yet.
//!
//! Rule 7: the data sources are the file being shared (sealing), the object and manifest bytes
//! (opening), the recipient public keys the caller passes in, and this device's share key in
//! the OS keyring (legacy `ai.citrate.core` service, [`KEY_ACCOUNT`]). No network here.
#![cfg_attr(not(test), allow(dead_code))]

use citrate_pqc::{envelope, kem, sym};
use hmac::digest::CtOutput;
use hmac::{Hmac, Mac};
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
/// A group id, in bytes (64 hex characters as text).
pub(crate) const GROUP_ID_LEN: usize = 32;
/// Where the sealed value starts in a version 2 object: magic, version, commitment.
pub(crate) const OBJECT_HEAD: usize = 8 + 1 + COMMIT_LEN;
/// The keyring account holding this device's share key.
pub const KEY_ACCOUNT: &str = "group-share-key-v1";

const RECIPIENT_LABEL: &[u8] = b"citrate.core.group-share.recipient.v1";
const LIST_LABEL: &[u8] = b"citrate.core.group-share.recipients.v1";
const COMMIT_LABEL: &[u8] = b"citrate.core.group-share.commit.v1";
const COMMIT_LEN: usize = 32;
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
    /// The group id is not 32 bytes of hex.
    BadGroup,
    /// A member key is not a valid X-Wing public key.
    BadKey,
    /// A sealed object came without its manifest.
    NoManifest,
    /// A manifest came with bytes that are not a sealed object.
    NotSealed,
    /// The object is a sealed share of a version this build does not read.
    UnknownVersion,
    /// The member keys given are not the manifest's recipients.
    ListMismatch,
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
            ShareRefusal::NotSealed => "this is not the sealed file its key list names",
            ShareRefusal::UnknownVersion => {
                "this shared file needs a newer version of the app to open"
            }
            ShareRefusal::ListMismatch => {
                "the member keys given are not the ones this shared file is sealed to"
            }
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

/// What the caller knows about a share before it reads the object: the version comes from
/// here, never from the object's own bytes.
#[derive(Clone, Copy)]
pub(crate) enum Carrier<'m> {
    /// The record of this CID says it is a version 1 share (clear, no manifest).
    ClearV1,
    /// The share came with this manifest, so it is a version 2 sealed share.
    Sealed(&'m [u8]),
}

/// What opening a share gave.
pub(crate) enum Opened {
    /// A version 1 share the caller expected: the object bytes are the file, as they are.
    Plain,
    /// A version 2 share: the file.
    Sealed(Zeroizing<Vec<u8>>),
}

/// Whether `object` has the shape of a version 2 sealed share. A description of bytes this
/// module wrote, for tests and logs: no read decides anything from it.
pub(crate) fn is_sealed(object: &[u8]) -> bool {
    object.len() >= OBJECT_HEAD && &object[..8] == OBJECT_MAGIC && object[8] == OBJECT_V2
}

/// The header of a version 2 object, checked: `Ok` only for this build's version.
fn sealed_head(object: &[u8]) -> Result<(), ShareRefusal> {
    if object.len() < 8 || &object[..8] != OBJECT_MAGIC {
        return Err(ShareRefusal::NotSealed);
    }
    match object.get(8) {
        Some(&OBJECT_V2) if object.len() >= OBJECT_HEAD => Ok(()),
        Some(&OBJECT_V2) | None => Err(ShareRefusal::NotSealed),
        Some(_) => Err(ShareRefusal::UnknownVersion),
    }
}

/// The public name of a member key inside a manifest.
pub(crate) fn recipient_id(public_key: &[u8]) -> [u8; ID_LEN] {
    let mut h = Sha256::new();
    h.update(RECIPIENT_LABEL);
    h.update(public_key);
    h.finalize().into()
}

/// The 32-byte group id from its text form: 64 hex characters, any case, with or without a
/// leading `0x`. One group has one id here, however it was written.
pub(crate) fn canonical_group(group: &str) -> Result<[u8; GROUP_ID_LEN], ShareRefusal> {
    let hex_part = group
        .strip_prefix("0x")
        .or_else(|| group.strip_prefix("0X"))
        .unwrap_or(group);
    let mut id = [0u8; GROUP_ID_LEN];
    if hex_part.len() != 2 * GROUP_ID_LEN || hex::decode_to_slice(hex_part, &mut id).is_err() {
        return Err(ShareRefusal::BadGroup);
    }
    Ok(id)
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

/// The commitment to the object key `key` for `group`: what ties one object to one key.
fn commitment(key: &[u8; KEY_LEN], group: &[u8]) -> Result<Hmac<Sha256>, ShareRefusal> {
    let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(key).map_err(|_| ShareRefusal::Seal)?;
    mac.update(COMMIT_LABEL);
    mac.update(&object_aad(group));
    Ok(mac)
}

/// The associated data of the sealed value: the object AAD and the commitment.
fn value_aad(group: &[u8], commit: &[u8]) -> Vec<u8> {
    let mut a = object_aad(group);
    a.extend_from_slice(commit);
    a
}

/// The digest of the whole ordered recipient list, bound into every wrap.
fn list_digest<'i>(ids: impl ExactSizeIterator<Item = &'i [u8; ID_LEN]>) -> [u8; ID_LEN] {
    let mut h = Sha256::new();
    h.update(LIST_LABEL);
    h.update((ids.len() as u16).to_be_bytes());
    for id in ids {
        h.update(id);
    }
    h.finalize().into()
}

fn wrap_aad(
    group: &[u8],
    digest: &[u8; ID_LEN],
    list: &[u8; ID_LEN],
    id: &[u8; ID_LEN],
) -> Vec<u8> {
    let mut a = framed(MANIFEST_MAGIC, MANIFEST_V1, group);
    a.extend_from_slice(digest);
    a.extend_from_slice(list);
    a.extend_from_slice(id);
    a
}

fn wrap_domain() -> envelope::Domain {
    envelope::Domain {
        magic: *WRAP.magic,
        hkdf_info: WRAP.hkdf_info,
    }
}

/// The manifest for `keys` (ordered, no repeats): a fresh wrap of `key` for each, every wrap
/// bound to the whole list.
fn manifest_for(
    key: &[u8; KEY_LEN],
    group: &[u8],
    digest: &[u8; ID_LEN],
    keys: &[([u8; ID_LEN], kem::HybridPublicKey)],
) -> Result<Vec<u8>, ShareRefusal> {
    let list = list_digest(keys.iter().map(|(id, _)| id));
    let mut manifest = framed(MANIFEST_MAGIC, MANIFEST_V1, group);
    manifest.extend_from_slice(digest);
    manifest.extend_from_slice(&(keys.len() as u16).to_be_bytes());
    for (id, pk) in keys {
        let aad = wrap_aad(group, digest, &list, id);
        let ct = envelope::seal(pk, &wrap_domain(), &aad, key).map_err(|_| ShareRefusal::Seal)?;
        put_entry(&mut manifest, id, &ct);
    }
    Ok(manifest)
}

/// The member keys in `recipients`, read and named, a key listed twice kept once.
fn read_keys(
    recipients: &[Vec<u8>],
) -> Result<Vec<([u8; ID_LEN], kem::HybridPublicKey)>, ShareRefusal> {
    let mut keys: Vec<([u8; ID_LEN], kem::HybridPublicKey)> = Vec::new();
    for raw in recipients {
        let id = recipient_id(raw);
        if keys.iter().any(|(seen, _)| *seen == id) {
            continue;
        }
        let pk = kem::HybridPublicKey::from_bytes(raw).map_err(|_| ShareRefusal::BadKey)?;
        keys.push((id, pk));
    }
    Ok(keys)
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
    if glen != GROUP_ID_LEN {
        return Err(bad);
    }
    let group = manifest.get(i..i + glen).ok_or(bad)?;
    i += glen;
    let mut digest = [0u8; ID_LEN];
    digest.copy_from_slice(manifest.get(i..i + ID_LEN).ok_or(bad)?);
    i += ID_LEN;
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
        entries,
    })
}

/// The recipient ids a manifest names, in order, **as written**: nothing here is checked, so
/// this is not for anything a member sees. [`verified_recipients`] is.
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
    let group = &canonical_group(group)?[..];
    let keys = read_keys(recipients)?;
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
    let commit = commitment(&key, group)?.finalize().into_bytes();
    let mut object = Vec::with_capacity(OBJECT_HEAD + sym::CPS1_MIN_LEN + plain.len());
    object.extend_from_slice(OBJECT_MAGIC);
    object.push(OBJECT_V2);
    object.extend_from_slice(&commit);
    object.extend_from_slice(
        &sym::seal_value(&sym_key, &value_aad(group, &commit), plain)
            .map_err(|_| ShareRefusal::Seal)?,
    );
    let digest: [u8; ID_LEN] = Sha256::digest(&object).into();
    let manifest = manifest_for(&key, group, &digest, &keys)?;
    Ok(SealedShare { object, manifest })
}

/// The object key from `sk`'s wrap and the manifest as read, after every check that needs no
/// cipher run on the file: the object is a version 2 object, the manifest is this group's and
/// this object's, this device's wrap opens under the whole recipient list, and the key it
/// holds is the one the object commits to.
fn unwrap_key<'m>(
    sk: &kem::HybridSecretKey,
    group: &[u8],
    object: &[u8],
    manifest: &'m [u8],
) -> Result<(Zeroizing<[u8; KEY_LEN]>, Manifest<'m>), ShareRefusal> {
    sealed_head(object)?;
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
    let list = list_digest(m.entries.iter().map(|(id, _)| id));
    let aad = wrap_aad(group, &digest, &list, &me);
    let opened =
        envelope::open(sk, &wrap_domain(), &aad, ct).map_err(|_| ShareRefusal::DoesNotOpen)?;
    if opened.len() != KEY_LEN {
        return Err(ShareRefusal::DoesNotOpen);
    }
    let mut key = Zeroizing::new([0u8; KEY_LEN]);
    key.copy_from_slice(&opened);
    // The key must be the one this object commits to, compared in constant time, before the
    // cipher runs.
    let expected = commitment(&key, group)
        .map_err(|_| ShareRefusal::DoesNotOpen)?
        .finalize();
    let mut held = [0u8; COMMIT_LEN];
    held.copy_from_slice(&object[9..OBJECT_HEAD]);
    if expected != CtOutput::new(held.into()) {
        return Err(ShareRefusal::DoesNotOpen);
    }
    Ok((key, m))
}

/// Open a share with `sk`. The version is the caller's statement: [`Carrier::Sealed`] needs a
/// version 2 object matching the manifest and a wrap for `sk`, and anything else is an error;
/// [`Carrier::ClearV1`] gives [`Opened::Plain`], except for bytes that start as a sealed
/// object, which are refused.
pub(crate) fn open_share(
    sk: &kem::HybridSecretKey,
    group: &str,
    object: &[u8],
    carrier: Carrier<'_>,
) -> Result<Opened, ShareRefusal> {
    let manifest = match carrier {
        Carrier::ClearV1 => return open_clear(object),
        Carrier::Sealed(manifest) => manifest,
    };
    let group = &canonical_group(group)?[..];
    let (key, _) = unwrap_key(sk, group, object, manifest)?;
    let sym_key = sym::SymKey::from_bytes(&key[..]).map_err(|_| ShareRefusal::DoesNotOpen)?;
    sym::open_value(
        &sym_key,
        &value_aad(group, &object[9..OBJECT_HEAD]),
        &object[OBJECT_HEAD..],
    )
    .map(Opened::Sealed)
    .map_err(|_| ShareRefusal::DoesNotOpen)
}

/// A share the caller expects to be version 1. Bytes that start as a sealed object are never
/// handed back as a file: this build's version without its manifest, any other version as
/// unknown.
fn open_clear(object: &[u8]) -> Result<Opened, ShareRefusal> {
    if object.len() >= 8 && &object[..8] == OBJECT_MAGIC {
        return Err(match object.get(8) {
            Some(&OBJECT_V2) | None => ShareRefusal::NoManifest,
            Some(_) => ShareRefusal::UnknownVersion,
        });
    }
    Ok(Opened::Plain)
}

/// The recipient ids of a share, in order, returned only after this device's own wrap opened
/// under exactly this list and the object's commitment held.
pub(crate) fn verified_recipients(
    sk: &kem::HybridSecretKey,
    group: &str,
    object: &[u8],
    manifest: &[u8],
) -> Result<Vec<[u8; ID_LEN]>, ShareRefusal> {
    let group = &canonical_group(group)?[..];
    let (_, m) = unwrap_key(sk, group, object, manifest)?;
    Ok(m.entries.iter().map(|(id, _)| *id).collect())
}

/// A member who can open adds `new_public_key` (a member who joined later). Returns the new
/// manifest; the object is unchanged. The list is bound into every wrap, so every recipient
/// gets a fresh wrap: `current` must hold the public keys of exactly the manifest's recipients
/// (any order), else [`ShareRefusal::ListMismatch`]. A key already named returns the manifest
/// as it is.
pub(crate) fn add_recipient(
    sk: &kem::HybridSecretKey,
    group: &str,
    object: &[u8],
    manifest: &[u8],
    current: &[Vec<u8>],
    new_public_key: &[u8],
) -> Result<Vec<u8>, ShareRefusal> {
    let group = &canonical_group(group)?[..];
    let (key, m) = unwrap_key(sk, group, object, manifest)?;
    let pk = kem::HybridPublicKey::from_bytes(new_public_key).map_err(|_| ShareRefusal::BadKey)?;
    let id = recipient_id(pk.as_bytes());
    if m.entries.iter().any(|(seen, _)| *seen == id) {
        return Ok(manifest.to_vec());
    }
    if m.entries.len() >= MAX_RECIPIENTS {
        return Err(ShareRefusal::TooManyRecipients);
    }
    let mut given = read_keys(current)?;
    if given.len() != m.entries.len() {
        return Err(ShareRefusal::ListMismatch);
    }
    // The manifest's order is kept; every id it names must have its key in `current`.
    let mut keys = Vec::with_capacity(m.entries.len() + 1);
    for (want, _) in &m.entries {
        let at = given
            .iter()
            .position(|(have, _)| have == want)
            .ok_or(ShareRefusal::ListMismatch)?;
        keys.push(given.swap_remove(at));
    }
    keys.push((id, pk));
    manifest_for(&key, group, &m.digest, &keys)
}

/// The next write of a share: open it (version 1 or 2, as the caller states) and seal it again
/// for `recipients` under a fresh key. Moves a version 1 share to version 2, and re-keys a
/// version 2 share when the membership changed. Never writes version 1.
pub(crate) fn reseal_for_members(
    sk: &kem::HybridSecretKey,
    group: &str,
    object: &[u8],
    carrier: Carrier<'_>,
    recipients: &[Vec<u8>],
) -> Result<SealedShare, ShareRefusal> {
    match open_share(sk, group, object, carrier)? {
        Opened::Plain => seal_for_members(group, object, recipients),
        Opened::Sealed(plain) => seal_for_members(group, &plain, recipients),
    }
}

// ------------------------------------------------------------- this device's share key

/// Serializes the mint and the erase, as `ipfs_seal` does: two callers on a fresh install must
/// not each mint a key.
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

/// This device's share public key (X-Wing, 1216 bytes), or `None` when none was minted: what
/// the other members seal to. Never mints.
pub(crate) fn own_public_key(keyring: &dyn Keyring) -> Result<Option<Vec<u8>>, ShareRefusal> {
    Ok(read_seed(keyring)?.map(|seed| kem::from_seed(&seed).1.as_bytes().to_vec()))
}

/// Mint this device's share key if it has none, and return its public key. The only function
/// here that writes a key: a deliberate act (joining or creating a group), never a read.
pub(crate) fn mint_own_key(keyring: &dyn Keyring) -> Result<Vec<u8>, ShareRefusal> {
    let _one_minter = MINT_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    if let Some(public) = own_public_key(keyring)? {
        return Ok(public);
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
    own_public_key(keyring)?.ok_or(ShareRefusal::Keychain)
}

/// Remove this device's share key (sign-out, data removal), whatever the record holds, and
/// check it is gone. After it, sealed shares do not open here and a later mint is a new key.
/// A device with no share key is `Ok`.
pub(crate) fn erase_own_key(keyring: &dyn Keyring) -> Result<(), ShareRefusal> {
    let _no_minter = MINT_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    keyring
        .delete(KEY_ACCOUNT)
        .map_err(|_| ShareRefusal::Keychain)?;
    match keyring.get(KEY_ACCOUNT) {
        Ok(None) => Ok(()),
        Ok(Some(left)) => {
            drop(Zeroizing::new(left));
            Err(ShareRefusal::Keychain)
        }
        Err(_) => Err(ShareRefusal::Keychain),
    }
}

/// [`open_share`] with this device's share key. A version 1 share needs no key; a version 2
/// share on a device with no share key is [`ShareRefusal::NotARecipient`]. Never mints.
pub(crate) fn open_share_here(
    keyring: &dyn Keyring,
    group: &str,
    object: &[u8],
    carrier: Carrier<'_>,
) -> Result<Opened, ShareRefusal> {
    if matches!(carrier, Carrier::ClearV1) {
        return open_clear(object);
    }
    let sk = own_secret_key(keyring)?.ok_or(ShareRefusal::NotARecipient)?;
    open_share(&sk, group, object, carrier)
}
