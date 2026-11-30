//! The pinned-artifact gate: circuit bytes are hashed and compared with the pin table BEFORE any
//! parser or interpreter sees them. A [`PinnedArtifact`] can only be built by [`check`] or [`load`],
//! so every consumer (the I3-4 prover's witness calculator and zkey reader) takes one and can never
//! be handed unchecked bytes.

use std::io::Read;
use std::path::Path;

use sha2::{Digest, Sha256};

use crate::pins::{MAX_DEPTH, MIN_DEPTH, WASM_SHA256, ZKEY_SHA256};

/// Largest artifact accepted from disk. The largest pinned file (depth-32 zkey) is 5,850,470 bytes;
/// anything far bigger is refused before it is hashed.
pub const MAX_ARTIFACT_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArtifactKind {
    /// `semaphore-<depth>.wasm`, the circom witness calculator.
    Wasm,
    /// `semaphore-<depth>.zkey`, the Groth16 proving key.
    Zkey,
}

impl ArtifactKind {
    pub fn extension(self) -> &'static str {
        match self {
            ArtifactKind::Wasm => "wasm",
            ArtifactKind::Zkey => "zkey",
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum ArtifactError {
    DepthNotSupported(u32),
    /// The bytes do not hash to the pin. Nothing was parsed.
    PinMismatch {
        kind: ArtifactKind,
        depth: u32,
        got: String,
    },
    TooLarge(u64),
    Io(String),
}

impl std::fmt::Display for ArtifactError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ArtifactError::DepthNotSupported(d) => write!(f, "membership circuit depth {d} is not supported (1..32)"),
            ArtifactError::PinMismatch { kind, depth, got } => write!(
                f,
                "semaphore-{depth}.{} does not match its pinned sha256 (got {got}); refused before use",
                kind.extension()
            ),
            ArtifactError::TooLarge(n) => write!(f, "membership circuit artifact is {n} bytes; refused before use"),
            ArtifactError::Io(e) => write!(f, "membership circuit artifact could not be read: {e}"),
        }
    }
}

impl std::error::Error for ArtifactError {}

/// The pinned sha256 (lowercase hex) for one artifact.
pub fn pin(kind: ArtifactKind, depth: u32) -> Result<&'static str, ArtifactError> {
    if !(MIN_DEPTH..=MAX_DEPTH).contains(&depth) {
        return Err(ArtifactError::DepthNotSupported(depth));
    }
    let i = (depth - 1) as usize;
    Ok(match kind {
        ArtifactKind::Wasm => WASM_SHA256[i],
        ArtifactKind::Zkey => ZKEY_SHA256[i],
    })
}

/// Where the pinned file is published. Fetching is never trusted: whatever is fetched still goes
/// through [`check`], so a changed or substituted file is refused.
pub fn source_url(kind: ArtifactKind, depth: u32) -> Result<String, ArtifactError> {
    pin(kind, depth)?;
    Ok(format!(
        "https://snark-artifacts.pse.dev/semaphore/{}/semaphore-{depth}.{}",
        crate::pins::ARTIFACT_RELEASE,
        kind.extension()
    ))
}

/// Bytes whose sha256 equals the pin for (kind, depth). Fields are private: built only by
/// [`check`] / [`load`].
pub struct PinnedArtifact {
    kind: ArtifactKind,
    depth: u32,
    bytes: Vec<u8>,
}

impl PinnedArtifact {
    pub fn kind(&self) -> ArtifactKind {
        self.kind
    }
    pub fn depth(&self) -> u32 {
        self.depth
    }
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
}

/// sha256 of `bytes` as lowercase hex.
pub fn sha256_hex(bytes: &[u8]) -> String {
    hex::encode(Sha256::digest(bytes))
}

/// Accepts `bytes` only if they hash to the pin. The comparison is over public data (the pin and
/// the artifact are both public), so it need not be constant time.
pub fn check(
    kind: ArtifactKind,
    depth: u32,
    bytes: Vec<u8>,
) -> Result<PinnedArtifact, ArtifactError> {
    let want = pin(kind, depth)?;
    let got = sha256_hex(&bytes);
    if got != want {
        return Err(ArtifactError::PinMismatch { kind, depth, got });
    }
    Ok(PinnedArtifact { kind, depth, bytes })
}

/// Reads a file (refusing anything over [`MAX_ARTIFACT_BYTES`]) and runs [`check`].
pub fn load(kind: ArtifactKind, depth: u32, path: &Path) -> Result<PinnedArtifact, ArtifactError> {
    pin(kind, depth)?;
    let f = std::fs::File::open(path).map_err(|e| ArtifactError::Io(e.kind().to_string()))?;
    let len = f
        .metadata()
        .map_err(|e| ArtifactError::Io(e.kind().to_string()))?
        .len();
    if len > MAX_ARTIFACT_BYTES {
        return Err(ArtifactError::TooLarge(len));
    }
    let mut bytes = Vec::with_capacity(len as usize);
    // take() bounds the read even if the file grows after the metadata call.
    f.take(MAX_ARTIFACT_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| ArtifactError::Io(e.kind().to_string()))?;
    if bytes.len() as u64 > MAX_ARTIFACT_BYTES {
        return Err(ArtifactError::TooLarge(bytes.len() as u64));
    }
    check(kind, depth, bytes)
}
