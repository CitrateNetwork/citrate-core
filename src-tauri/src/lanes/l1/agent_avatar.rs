//! L1-WP20 part c (planset v060, lanes/L1_AGENT_RUNTIME.md WP20): the member's agent avatar files.
//!
//! A picture the member picks for their agent is kept as `<app data>/agent/avatar/<sha256>`, named
//! by the SHA-256 of its bytes (the name the profile slice stores, `src/agent/agentProfile.ts`).
//! The same check as the webview's `checkAvatarFile` applies here, where it counts: PNG, JPEG or
//! WebP by their own signature (never a file name or a declared type; SVG is refused because it can
//! carry script), at most 1 MB. A read takes only a lowercase sha256 name, re-hashes the bytes and
//! re-checks the type, so a file swapped on disk is refused rather than shown.
//!
//! Data source (Rule 7): the member's own picture, sent by the webview as base64; the files under
//! the app data folder.

use base64::Engine as _;
use sha2::Digest as _;
use std::path::{Path, PathBuf};

/// The largest avatar, in bytes (the webview's `MAX_AVATAR_BYTES`).
pub const MAX_AVATAR_BYTES: usize = 1024 * 1024;
/// The longest base64 text a 1 MB picture encodes to (padded), checked before decoding.
pub const MAX_UPLOAD_B64: usize = MAX_AVATAR_BYTES.div_ceil(3) * 4;

const TOO_BIG: &str = "a picture can be at most 1 MB";

/// The picture's type by its own signature, or why it is not an avatar.
pub fn image_type(bytes: &[u8]) -> Result<&'static str, String> {
    if bytes.is_empty() {
        return Err("the file is empty".into());
    }
    if bytes.len() > MAX_AVATAR_BYTES {
        return Err(TOO_BIG.into());
    }
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Ok("image/png");
    }
    if bytes.starts_with(b"\xff\xd8\xff") {
        return Ok("image/jpeg");
    }
    if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        return Ok("image/webp");
    }
    Err("a picture must be a PNG, JPEG or WebP file".into())
}

/// The webview's base64 upload, refused before decoding when it is longer than any 1 MB picture.
pub fn decode_upload(b64: &str) -> Result<Vec<u8>, String> {
    if b64.len() > MAX_UPLOAD_B64 {
        return Err(TOO_BIG.into());
    }
    base64::engine::general_purpose::STANDARD
        .decode(b64)
        .map_err(|_| "the picture did not arrive intact".to_string())
}

fn is_sha256_name(name: &str) -> bool {
    name.len() == 64 && name.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// The avatar folder.
pub struct AvatarStore {
    dir: PathBuf,
}

impl AvatarStore {
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    /// `<app data>/agent/avatar`.
    pub fn for_app(app: &tauri::AppHandle) -> Result<Self, String> {
        use tauri::Manager;
        let data = app.path().app_data_dir().map_err(|e| e.to_string())?;
        Ok(Self::new(data.join("agent").join("avatar")))
    }

    #[cfg(test)]
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Keep `bytes` (checked first) and return its name, the lowercase hex SHA-256. Saving a
    /// picture that is already kept changes nothing.
    pub fn save(&self, bytes: &[u8]) -> Result<String, String> {
        image_type(bytes)?;
        let name = hex::encode(sha2::Sha256::digest(bytes));
        let path = self.dir.join(&name);
        if std::fs::read(&path).is_ok_and(|have| have == bytes) {
            return Ok(name);
        }
        std::fs::create_dir_all(&self.dir)
            .map_err(|e| format!("could not keep the picture: {e}"))?;
        write_private(&path, bytes).map_err(|e| format!("could not keep the picture: {e}"))?;
        Ok(name)
    }

    /// The kept picture `name` as a `data:` URL for an `<img>` (the app's CSP allows `data:`
    /// images). Refuses a name that is not a sha256, a missing file, and a file whose bytes no
    /// longer hash to its name or are no longer a picture.
    pub fn data_url(&self, name: &str) -> Result<String, String> {
        if !is_sha256_name(name) {
            return Err("not an avatar name".into());
        }
        let bytes = std::fs::read(self.dir.join(name))
            .map_err(|_| "that picture is not kept here".to_string())?;
        if hex::encode(sha2::Sha256::digest(&bytes)) != name {
            return Err("the kept picture was changed on disk; pick it again".into());
        }
        let mime = image_type(&bytes)?;
        let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
        Ok(format!("data:{mime};base64,{b64}"))
    }
}

/// Write `bytes` to `path` through a `0600` temp file in the same folder, then rename it over.
fn write_private(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    use std::io::Write;
    let tmp = path.with_extension("tmp");
    let _ = std::fs::remove_file(&tmp);
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut f = opts.open(&tmp)?;
    let written = f
        .write_all(bytes)
        .and_then(|()| f.sync_all())
        .and_then(|()| {
            drop(f);
            std::fs::rename(&tmp, path)
        });
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    written
}

/// **agent_avatar_save**: keep the member's picture; resolves with its sha256 name, which the
/// webview stores in the agent profile.
/// Data source: the member's own picture (base64 from the webview), kept in `<app data>/agent/avatar`.
#[tauri::command]
pub async fn agent_avatar_save(
    app: tauri::AppHandle,
    data_base64: String,
) -> std::result::Result<String, String> {
    crate::blocking::off_main(move || {
        let bytes = decode_upload(&data_base64)?;
        AvatarStore::for_app(&app)?.save(&bytes)
    })
    .await
}

/// **agent_avatar_read**: a kept picture as a `data:` URL.
/// Data source: the picture files in `<app data>/agent/avatar`.
#[tauri::command]
pub async fn agent_avatar_read(
    app: tauri::AppHandle,
    sha256: String,
) -> std::result::Result<String, String> {
    crate::blocking::off_main(move || AvatarStore::for_app(&app)?.data_url(&sha256)).await
}

#[cfg(test)]
#[path = "agent_avatar_tests.rs"]
mod tests;
