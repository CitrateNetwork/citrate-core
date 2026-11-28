//! L6-WP08a: the signed MCP subregistry, the Citrate curated mirror of the official MCP Registry
//! (`registry.modelcontextprotocol.io`).
//!
//! The document is JSON plus a detached minisign signature over its exact bytes, made offline with
//! the **catalog key** (the same custody as the Store catalog) but under its own trusted-comment
//! domain, [`SUBREGISTRY_DOMAIN`]: a Store catalog signature never passes as a subregistry
//! signature, and the reverse. It reuses the catalog verification core: prehashed Ed25519 only,
//! the size cap before anything else, nothing in the JSON read before the signature verifies,
//! anti-rollback by sequence (persisted on disk by [`verify_and_record`]), and a bounded lifetime.
//!
//! **Key slot.** The trust root is the catalog key slot, [`PRODUCTION_CATALOG_PUBKEY`], which is
//! EMPTY until the owner's key ceremony. Until then [`subregistry_trust_root`] refuses with
//! [`SubregistryError::KeyNotIssued`] ("Signed catalog not available yet: signing key not
//! issued"), and the app lists only the verified brand servers compiled into it. No placeholder
//! key exists here (`tests/mcp_subregistry.rs` scans this file for one).
//!
//! **Schema v1.** The entry shape follows the official registry `server.json` (`name`, `title`,
//! `description`, `version`, `remotes`, `packages`), with the Citrate review record under
//! `_meta["ai.citrate/curation"] = { trust, reviewedAt, toolSnapshotSha256 }`. Unlike the Store
//! catalog (first-party only), entries may be third-party servers, but only with that record. An
//! entry names at least one https remote or one package pinned to an exact version. Any entry
//! that breaks a rule refuses the whole document.
//!
//! Rule 3: nothing here holds a private key or signs. The mirror builder (`tools/mcp-mirror/`)
//! writes the unsigned document; the owner signs it offline.
use std::collections::BTreeSet;
use std::fs::OpenOptions;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use sha2::Digest as _;

use crate::catalog::{catalog_trust_root_from, CatalogError, PRODUCTION_CATALOG_PUBKEY};
use crate::error::ComponentError;
use crate::key::TrustRoot;
use crate::manifest::verify_detached;

pub const SUBREGISTRY_SCHEMA: u32 = 1;
/// Trusted-comment domain of a subregistry signature.
pub const SUBREGISTRY_DOMAIN: &str = "citrate-mcp-subregistry-v1";
/// Checked before the signature and before any parsing.
pub const MAX_SUBREGISTRY_BYTES: usize = 2 << 20;
/// The longest a subregistry may be valid for (the builder runs weekly; same bound as the Store).
pub const MAX_SUBREGISTRY_LIFETIME_SECS: u64 = 31 * 86_400;
/// How far `issued_at` may be ahead of the local clock.
pub const CLOCK_SKEW_SECS: u64 = 600;
const MAX_SERVERS: usize = 2048;
const MAX_REMOTES: usize = 8;
const MAX_PACKAGES: usize = 8;
const MAX_NAME: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SubregistryError {
    /// The catalog key slot is empty (the key ceremony has not happened).
    KeyNotIssued,
    /// The configured key does not parse, or is a key the subregistry must not trust.
    BadKey(String),
    /// The signature does not decode, is the wrong algorithm, or does not verify.
    SignatureInvalid(String),
    /// A valid signature made for another purpose (a Store catalog or component manifest).
    WrongPurpose,
    /// Larger than the cap; refused before the signature or the parser saw it.
    TooLarge {
        limit: usize,
    },
    /// Signed, but not JSON of the schema, or a field is out of bounds.
    Malformed(String),
    Expired,
    NotYetValid,
    /// Older than the subregistry already seen.
    Rollback {
        seen: u64,
        got: u64,
    },
    /// The persisted last-seen record cannot be read or written. Never silently reset: the
    /// sequence in it is what stops a replayed older document.
    State(String),
}

impl std::fmt::Display for SubregistryError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        use SubregistryError::*;
        match self {
            KeyNotIssued => f.write_str("Signed catalog not available yet: signing key not issued"),
            BadKey(m) => write!(f, "the catalog key is not usable: {m}"),
            SignatureInvalid(m) => write!(f, "the signed catalog signature did not verify: {m}"),
            WrongPurpose => f.write_str("the signed catalog was signed for a different purpose"),
            TooLarge { limit } => write!(f, "the signed catalog is larger than {limit} bytes"),
            Malformed(m) => write!(f, "the signed catalog is not valid: {m}"),
            Expired => f.write_str("the signed catalog has expired"),
            NotYetValid => f.write_str("the signed catalog is not valid yet (check the clock)"),
            Rollback { seen, got } => write!(
                f,
                "the signed catalog is older than the one already seen (sequence {got} < {seen})"
            ),
            State(m) => write!(
                f,
                "the signed catalog record on this machine is unreadable: {m}"
            ),
        }
    }
}

impl std::error::Error for SubregistryError {}

fn from_catalog(e: CatalogError) -> SubregistryError {
    match e {
        CatalogError::KeyNotIssued => SubregistryError::KeyNotIssued,
        CatalogError::BadKey(m) => SubregistryError::BadKey(m),
        CatalogError::SignatureInvalid(m) => SubregistryError::SignatureInvalid(m),
        CatalogError::WrongPurpose => SubregistryError::WrongPurpose,
        other => SubregistryError::Malformed(other.to_string()),
    }
}

fn from_component(e: ComponentError) -> SubregistryError {
    match e {
        ComponentError::KeyNotConfigured => SubregistryError::KeyNotIssued,
        ComponentError::BadKey(m) => SubregistryError::BadKey(m),
        ComponentError::SignatureInvalid(m) => SubregistryError::SignatureInvalid(m),
        ComponentError::WrongTrustedComment => SubregistryError::WrongPurpose,
        other => SubregistryError::Malformed(other.to_string()),
    }
}

/// The production trust root (the catalog key slot), or [`SubregistryError::KeyNotIssued`]
/// while the slot is empty.
pub fn subregistry_trust_root() -> Result<TrustRoot, SubregistryError> {
    subregistry_trust_root_from(PRODUCTION_CATALOG_PUBKEY)
}

/// [`subregistry_trust_root`] over a given slot, with the catalog key-separation rule (never the
/// app-updater key or the component key).
pub fn subregistry_trust_root_from(slot: Option<&str>) -> Result<TrustRoot, SubregistryError> {
    catalog_trust_root_from(slot).map_err(from_catalog)
}

/// The Citrate review level of a mirrored entry. A closed set: an unknown value refuses the
/// document. "Registry, unreviewed" and "member added" never appear in a signed subregistry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Trust {
    VerifiedBrand,
    Curated,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Transport {
    #[serde(rename = "streamable-http")]
    StreamableHttp,
    #[serde(rename = "sse")]
    Sse,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RegistryType {
    Npm,
    Pypi,
    Oci,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Remote {
    #[serde(rename = "type")]
    pub transport: Transport,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Package {
    #[serde(rename = "registryType")]
    pub registry_type: RegistryType,
    pub identifier: String,
    /// An exact version: never `latest` or a range.
    pub version: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Curation {
    pub trust: Trust,
    /// `YYYY-MM-DD` of the human review.
    #[serde(rename = "reviewedAt")]
    pub reviewed_at: String,
    /// Lowercase hex SHA-256 of the reviewed `tools/list` snapshot, when one was taken.
    #[serde(
        rename = "toolSnapshotSha256",
        default,
        skip_serializing_if = "Option::is_none"
    )]
    pub tool_snapshot_sha256: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EntryMeta {
    #[serde(rename = "ai.citrate/curation")]
    pub curation: Curation,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServerEntry {
    /// The official registry name, `<reverse-dns namespace>/<server>`.
    pub name: String,
    pub title: String,
    pub description: String,
    pub version: String,
    #[serde(default)]
    pub remotes: Vec<Remote>,
    #[serde(default)]
    pub packages: Vec<Package>,
    #[serde(rename = "_meta")]
    pub meta: EntryMeta,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Subregistry {
    pub schema: u32,
    pub sequence: u64,
    /// Unix seconds.
    pub issued_at: u64,
    /// Unix seconds; refused from this instant on.
    pub expires_at: u64,
    pub servers: Vec<ServerEntry>,
}

/// The last subregistry this machine accepted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SeenSubregistry {
    pub sequence: u64,
    /// SHA-256 of the document bytes, hex.
    pub digest_hex: String,
}

/// A subregistry whose size, signature, fields, freshness and sequence all checked out. Only
/// [`verify_subregistry`] makes one.
///
/// ```compile_fail
/// use citrate_components::mcp_subregistry::{Subregistry, VerifiedSubregistry};
/// fn forge(d: Subregistry) -> VerifiedSubregistry {
///     VerifiedSubregistry { document: d, digest_hex: String::new() }
/// }
/// ```
#[derive(Debug, Clone)]
pub struct VerifiedSubregistry {
    document: Subregistry,
    digest_hex: String,
}

impl VerifiedSubregistry {
    pub fn document(&self) -> &Subregistry {
        &self.document
    }

    pub fn digest_hex(&self) -> &str {
        &self.digest_hex
    }

    pub fn seen(&self) -> SeenSubregistry {
        SeenSubregistry {
            sequence: self.document.sequence,
            digest_hex: self.digest_hex.clone(),
        }
    }
}

fn malformed(m: impl Into<String>) -> SubregistryError {
    SubregistryError::Malformed(m.into())
}

fn rollback_check(seen: &SeenSubregistry, got: &SeenSubregistry) -> Result<(), SubregistryError> {
    if got.sequence < seen.sequence
        || (got.sequence == seen.sequence && got.digest_hex != seen.digest_hex)
    {
        return Err(SubregistryError::Rollback {
            seen: seen.sequence,
            got: got.sequence,
        });
    }
    Ok(())
}

/// Verifies `bytes` against the detached minisign signature `sig_text`.
///
/// Order: size cap, signature (key, prehash, domain), then JSON, fields, freshness and sequence.
pub fn verify_subregistry(
    bytes: &[u8],
    sig_text: &str,
    root: &TrustRoot,
    last_seen: Option<&SeenSubregistry>,
    now: u64,
) -> Result<VerifiedSubregistry, SubregistryError> {
    if bytes.len() > MAX_SUBREGISTRY_BYTES {
        return Err(SubregistryError::TooLarge {
            limit: MAX_SUBREGISTRY_BYTES,
        });
    }
    verify_detached(root, sig_text, bytes, SUBREGISTRY_DOMAIN).map_err(from_component)?;
    let document: Subregistry =
        serde_json::from_slice(bytes).map_err(|e| malformed(format!("json: {e}")))?;
    validate(&document)?;
    if document.issued_at > now.saturating_add(CLOCK_SKEW_SECS) {
        return Err(SubregistryError::NotYetValid);
    }
    if now >= document.expires_at {
        return Err(SubregistryError::Expired);
    }
    let verified = VerifiedSubregistry {
        digest_hex: hex::encode(sha2::Sha256::digest(bytes)),
        document,
    };
    if let Some(seen) = last_seen {
        rollback_check(seen, &verified.seen())?;
    }
    Ok(verified)
}

/// Reads the persisted last-seen record. A missing file is `None` (first run); a file that does
/// not parse is [`SubregistryError::State`], never treated as missing.
pub fn load_seen(path: &Path) -> Result<Option<SeenSubregistry>, SubregistryError> {
    match std::fs::read(path) {
        Ok(b) => serde_json::from_slice(&b)
            .map(Some)
            .map_err(|e| SubregistryError::State(format!("{}: {e}", path.display()))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(SubregistryError::State(format!("{}: {e}", path.display()))),
    }
}

fn sibling(path: &Path, suffix: &str) -> PathBuf {
    let mut p = path.as_os_str().to_owned();
    p.push(suffix);
    PathBuf::from(p)
}

/// A temp file next to `path` that no other writer shares: created exclusively (`create_new`)
/// under a name holding the process id, a per-process counter and the clock.
fn create_unique_temp(path: &Path) -> std::io::Result<(PathBuf, std::fs::File)> {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    loop {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let tmp = sibling(path, &format!(".{}.{nanos}.{n}.tmp", std::process::id()));
        match OpenOptions::new().write(true).create_new(true).open(&tmp) {
            Ok(f) => return Ok((tmp, f)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
}

/// Makes the rename of `path` durable before success is reported. On Unix the parent directory is
/// synced, which commits the directory entry. Windows has no directory handle in `std`; there the
/// replaced file is reopened and flushed (`FlushFileBuffers`), and NTFS journals the rename.
fn sync_rename(path: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        let dir = match path.parent() {
            Some(d) if !d.as_os_str().is_empty() => d,
            _ => Path::new("."),
        };
        std::fs::File::open(dir)?.sync_all()
    }
    #[cfg(not(unix))]
    {
        OpenOptions::new().write(true).open(path)?.sync_all()
    }
}

fn write_synced_and_replace(
    mut file: std::fs::File,
    tmp: &Path,
    path: &Path,
    bytes: &[u8],
) -> std::io::Result<()> {
    file.write_all(bytes)?;
    file.sync_all()?;
    drop(file);
    std::fs::rename(tmp, path)
}

/// Persists `seen`, refusing to lower the record.
///
/// The read, the rollback check and the replacement run under an exclusive interprocess lock on
/// `<path>.lock`, so two writers can never both pass the check against the same old record and
/// leave the lower one on disk. The record is written to a unique sibling temp file, synced,
/// renamed over `path`, and the rename is synced before this returns `Ok`: a reported acceptance
/// survives a crash or power loss, and the next launch never sees a missing record in its place.
pub fn record_seen(path: &Path, seen: &SeenSubregistry) -> Result<(), SubregistryError> {
    let state = |e: std::io::Error| SubregistryError::State(format!("{}: {e}", path.display()));
    let json = serde_json::to_vec(seen).map_err(|e| SubregistryError::State(e.to_string()))?;
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(sibling(path, ".lock"))
        .map_err(state)?;
    lock.lock().map_err(state)?;
    // The lock is released when `lock` drops, on every return path below.
    if let Some(prev) = load_seen(path)? {
        rollback_check(&prev, seen)?;
    }
    let (tmp, file) = create_unique_temp(path).map_err(state)?;
    if let Err(e) = write_synced_and_replace(file, &tmp, path, &json) {
        // Best effort: the temp file holds no record a reader would ever load.
        let _ = std::fs::remove_file(&tmp);
        return Err(state(e));
    }
    sync_rename(path).map_err(state)?;
    drop(lock);
    Ok(())
}

/// [`verify_subregistry`] against the record at `seen_path`, recording the accepted document
/// there. A refused document is never recorded, and a refusal never lowers the record.
pub fn verify_and_record(
    bytes: &[u8],
    sig_text: &str,
    root: &TrustRoot,
    seen_path: &Path,
    now: u64,
) -> Result<VerifiedSubregistry, SubregistryError> {
    let last = load_seen(seen_path)?;
    let verified = verify_subregistry(bytes, sig_text, root, last.as_ref(), now)?;
    record_seen(seen_path, &verified.seen())?;
    Ok(verified)
}

/// `<namespace>/<server>`: a reverse-DNS namespace (letters, digits, `.` and `-`, starting with a
/// letter or digit), one `/`, then letters, digits, `.`, `_` and `-`.
fn is_registry_name(s: &str) -> bool {
    let Some((ns, server)) = s.split_once('/') else {
        return false;
    };
    let ns_ok = ns.bytes().next().is_some_and(|c| c.is_ascii_alphanumeric())
        && ns
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-'));
    // `.` and `..` segments are refused so a consumer that keys or paths by name never walks up.
    let ns_ok = ns_ok && !ns.contains("..");
    let server_ok = !server.is_empty()
        && server != "."
        && server != ".."
        && server
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'));
    s.len() <= MAX_NAME && ns_ok && server_ok
}

/// An exact version: letters, digits, `.`, `+`, `-`, `_`; not `latest`, not starting with `.`.
fn is_pinned_version(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 64
        && !s.eq_ignore_ascii_case("latest")
        && s.bytes().next().is_some_and(|c| c.is_ascii_alphanumeric())
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'+' | b'-' | b'_'))
}

/// A package identifier under its registry's own name rules, so no selector rides in it past the
/// pin in `version` (`foo@latest`, `npm:other`, `github:org/repo`, `pkg@https://...`):
/// - npm: `[@scope/]name`, lowercase letters, digits, `.`, `_`, `-`; one `@` only as the scope
///   prefix, one `/` only after a scope, no `:`.
/// - PyPI: a PEP 508 name, letters, digits, `.`, `_`, `-`, starting and ending alphanumeric.
/// - OCI: a repository reference (`host[:port]/path`) with no `@digest` and no `:tag` in the last
///   segment; the digest belongs in `version`.
fn is_package_identifier(registry: RegistryType, s: &str) -> bool {
    if s.is_empty() || s.len() > 214 || s.contains("..") {
        return false;
    }
    let npm_part = |p: &str| {
        p.bytes()
            .next()
            .is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
            && p.bytes().all(|c| {
                c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'.' | b'_' | b'-')
            })
    };
    match registry {
        RegistryType::Npm => match s.strip_prefix('@') {
            Some(scoped) => scoped
                .split_once('/')
                .is_some_and(|(scope, name)| npm_part(scope) && npm_part(name)),
            None => npm_part(s),
        },
        RegistryType::Pypi => {
            let b = s.as_bytes();
            b[0].is_ascii_alphanumeric()
                && b[b.len() - 1].is_ascii_alphanumeric()
                && b.iter()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'))
        }
        RegistryType::Oci => {
            let last = s.rsplit('/').next().unwrap_or("");
            s.bytes().next().is_some_and(|c| c.is_ascii_alphanumeric())
                && s.bytes().all(|c| {
                    c.is_ascii_alphanumeric() || matches!(c, b'/' | b'.' | b'_' | b'-' | b':')
                })
                && !last.contains(':')
        }
    }
}

fn is_numeric_id(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit()) && (s.len() == 1 || !s.starts_with('0'))
}

fn dot_ids_ok(s: &str, numeric_no_leading_zero: bool) -> bool {
    s.split('.').all(|id| {
        !id.is_empty()
            && id.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
            && (!numeric_no_leading_zero
                || !id.bytes().all(|c| c.is_ascii_digit())
                || is_numeric_id(id))
    })
}

/// One exact npm release: SemVer 2.0 `MAJOR.MINOR.PATCH[-prerelease][+build]`. Ranges (`^1`,
/// `1.x`, `>=1`), wildcards and dist-tags (`latest`, `next`) are not exact and resolve to
/// different releases over time.
fn is_npm_exact(s: &str) -> bool {
    let (core_pre, build) = match s.split_once('+') {
        Some((a, b)) => (a, Some(b)),
        None => (s, None),
    };
    let (core, pre) = match core_pre.split_once('-') {
        Some((a, b)) => (a, Some(b)),
        None => (core_pre, None),
    };
    let parts: Vec<&str> = core.split('.').collect();
    parts.len() == 3
        && parts.into_iter().all(is_numeric_id)
        && pre.is_none_or(|p| dot_ids_ok(p, true))
        && build.is_none_or(|b| dot_ids_ok(b, false))
}

fn digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|c| c.is_ascii_digit())
}

/// One exact PyPI release in PEP 440 normal form: `[N!]N(.N)*[{a|b|rc}N][.postN][.devN][+local]`.
/// Specifiers (`>=`, `~=`, `==1.*`), wildcards and names are not exact.
fn is_pypi_exact(s: &str) -> bool {
    let (public, local) = match s.split_once('+') {
        Some((a, b)) => (a, Some(b)),
        None => (s, None),
    };
    if let Some(l) = local {
        let ok = l.split('.').all(|seg| {
            !seg.is_empty()
                && seg
                    .bytes()
                    .all(|c| c.is_ascii_digit() || c.is_ascii_lowercase())
        });
        if !ok {
            return false;
        }
    }
    let mut rest = match public.split_once('!') {
        Some((epoch, r)) if digits(epoch) => r,
        Some(_) => return false,
        None => public,
    };
    if let Some((r, dev)) = rest.rsplit_once(".dev") {
        if !digits(dev) {
            return false;
        }
        rest = r;
    }
    if let Some((r, post)) = rest.rsplit_once(".post") {
        if !digits(post) {
            return false;
        }
        rest = r;
    }
    let release_end = rest
        .find(|c: char| !(c.is_ascii_digit() || c == '.'))
        .unwrap_or(rest.len());
    let (release, pre) = rest.split_at(release_end);
    let release_ok = release.split('.').all(digits);
    let pre_ok = pre.is_empty()
        || ["rc", "a", "b"]
            .iter()
            .any(|tag| pre.strip_prefix(tag).is_some_and(digits));
    release_ok && pre_ok
}

/// An immutable OCI image reference: `sha256:<64 lowercase hex>`. A tag (`1.0.0`, `latest`) can be
/// re-pushed with different content.
fn is_oci_digest(s: &str) -> bool {
    s.strip_prefix("sha256:").is_some_and(is_sha256_hex)
}

/// A package `version` that names exactly one artifact under its registry's own rules.
fn is_exact_pin(registry: RegistryType, s: &str) -> bool {
    s.len() <= 128
        && match registry {
            RegistryType::Npm => is_npm_exact(s),
            RegistryType::Pypi => is_pypi_exact(s),
            RegistryType::Oci => is_oci_digest(s),
        }
}

/// A DNS hostname: at least two dot-separated labels of letters, digits and `-` (1 to 63 chars,
/// no leading or trailing `-`), at most 253 chars, and a top-level label that is not all digits.
/// IP literals are refused: a curated remote names its publisher's domain.
fn is_dns_host(h: &str) -> bool {
    let labels: Vec<&str> = h.split('.').collect();
    h.len() <= 253
        && labels.len() >= 2
        && labels.iter().all(|l| {
            !l.is_empty()
                && l.len() <= 63
                && !l.starts_with('-')
                && !l.ends_with('-')
                && l.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
        })
        && labels.last().is_some_and(|tld| !is_ipv4_number(tld))
        && !labels
            .last()
            .is_some_and(|tld| tld.eq_ignore_ascii_case("localhost"))
}

/// A label a WHATWG URL parser reads as an IPv4 number (decimal, octal `0177`, or hex `0x7f` /
/// `0x`), which makes the whole host an IPv4 address: `https://127.0.0.0x1/` is loopback.
fn is_ipv4_number(label: &str) -> bool {
    match label
        .strip_prefix("0x")
        .or_else(|| label.strip_prefix("0X"))
    {
        Some(hex) => hex.bytes().all(|c| c.is_ascii_hexdigit()),
        None => label.bytes().all(|c| c.is_ascii_digit()),
    }
}

/// A remote endpoint: `https://<dns host>[:<port>]<path>`, with no credentials, no IP literal and
/// an explicit port (when present) in 1..=65535. Printable ASCII only, at most 2048 chars. The
/// authority is parsed, not prefix-matched: `https://:443/mcp` has no host and is refused.
fn is_remote_url(s: &str) -> bool {
    if s.len() > 2048 || !s.bytes().all(|c| c.is_ascii_graphic()) {
        return false;
    }
    let Some(rest) = s.strip_prefix("https://") else {
        return false;
    };
    let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
    let (authority, tail) = rest.split_at(end);
    if authority.contains(['@', '[', ']', '\\']) || tail.contains('\\') {
        return false;
    }
    let (host, port) = match authority.split_once(':') {
        Some((h, p)) => (h, Some(p)),
        None => (authority, None),
    };
    let port_ok = port.is_none_or(|p| {
        digits(p) && p.len() <= 5 && p.parse::<u32>().is_ok_and(|n| (1..=65_535).contains(&n))
    });
    is_dns_host(host) && port_ok
}

fn is_date(s: &str) -> bool {
    let b = s.as_bytes();
    let shape = b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && b.iter()
            .enumerate()
            .all(|(i, c)| i == 4 || i == 7 || c.is_ascii_digit());
    let two = |i: usize| u32::from(b[i] - b'0') * 10 + u32::from(b[i + 1] - b'0');
    shape && (1..=12).contains(&two(5)) && (1..=31).contains(&two(8))
}

/// Invisible format characters (Unicode Cf) that can reorder or hide text in a title: bidi
/// embeddings, overrides and isolates, zero-width characters, the soft hyphen and the BOM.
fn is_invisible_format(c: char) -> bool {
    matches!(
        c,
        '\u{00AD}'
            | '\u{061C}'
            | '\u{180E}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{2069}'
            | '\u{FEFF}'
    )
}

fn is_sha256_hex(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
}

fn text_ok(s: &str, max: usize, multiline: bool) -> bool {
    !s.trim().is_empty()
        && s.chars().count() <= max
        && !s
            .chars()
            .any(|c| (c.is_control() && !(multiline && c == '\n')) || is_invisible_format(c))
}

fn validate_entry(e: &ServerEntry) -> Result<(), SubregistryError> {
    let what = e.name.as_str();
    if !text_ok(&e.title, 80, false) {
        return Err(malformed(format!("{what}: title")));
    }
    if !text_ok(&e.description, 600, true) {
        return Err(malformed(format!("{what}: description")));
    }
    if !is_pinned_version(&e.version) {
        return Err(malformed(format!("{what}: version {:?}", e.version)));
    }
    if e.remotes.is_empty() && e.packages.is_empty() {
        return Err(malformed(format!(
            "{what}: an entry needs a remote or a package"
        )));
    }
    if e.remotes.len() > MAX_REMOTES || e.packages.len() > MAX_PACKAGES {
        return Err(malformed(format!("{what}: too many remotes or packages")));
    }
    for r in &e.remotes {
        if !is_remote_url(&r.url) {
            return Err(malformed(format!(
                "{what}: remote url must be https with a host"
            )));
        }
    }
    for p in &e.packages {
        if !is_package_identifier(p.registry_type, &p.identifier) {
            return Err(malformed(format!("{what}: package identifier")));
        }
        if !is_exact_pin(p.registry_type, &p.version) {
            return Err(malformed(format!(
                "{what}: package {} must be pinned to an exact version",
                p.identifier
            )));
        }
    }
    let c = &e.meta.curation;
    if !is_date(&c.reviewed_at) {
        return Err(malformed(format!("{what}: reviewedAt must be YYYY-MM-DD")));
    }
    if let Some(h) = &c.tool_snapshot_sha256 {
        if !is_sha256_hex(h) {
            return Err(malformed(format!(
                "{what}: toolSnapshotSha256 must be 64 lowercase hex"
            )));
        }
    }
    Ok(())
}

/// Field rules. Every rule has a test in `tests/mcp_subregistry.rs`.
pub fn validate(d: &Subregistry) -> Result<(), SubregistryError> {
    if d.schema != SUBREGISTRY_SCHEMA {
        return Err(malformed(format!(
            "schema {} (expected {SUBREGISTRY_SCHEMA})",
            d.schema
        )));
    }
    if d.expires_at <= d.issued_at {
        return Err(malformed("expires_at is not after issued_at"));
    }
    if d.expires_at - d.issued_at > MAX_SUBREGISTRY_LIFETIME_SECS {
        return Err(malformed("valid for longer than the maximum lifetime"));
    }
    if d.servers.len() > MAX_SERVERS {
        return Err(malformed("too many servers"));
    }
    let mut names = BTreeSet::new();
    for e in &d.servers {
        if !is_registry_name(&e.name) {
            return Err(malformed(format!("server name {:?}", e.name)));
        }
        if !names.insert(e.name.as_str()) {
            return Err(malformed(format!("duplicate server {}", e.name)));
        }
        validate_entry(e)?;
    }
    Ok(())
}
