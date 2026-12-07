//! L5-WP11 (planset v060, AR-E7.4, F-16): voice in, part b. On-device speech to text through the
//! bundled whisper.cpp `whisper-server` (lead decision Q3: it ships inside the app, like
//! llama-server).
//!
//! Data sources (Rule 7):
//! - **The model:** [`WHISPER_MODEL`], read from the Hugging Face tree of `ggerganov/whisper.cpp`
//!   at commit 5359861c on 2026-11-30 (file, size, LFS sha256; card licence MIT). It downloads
//!   through the model path (`ModelManager::download_and_verify`: pinned size, resumable `.part`,
//!   streamed sha256 verify) into `<app data>/voice/models/`, and it is passed to whisper-server
//!   only when its bytes hash to the pin right before launch ([`launch_model`]).
//! - **The engine:** the bundled `whisper/whisper-server[.exe]` in the resource dir
//!   ([`bundled_whisper_path`]), or `CITRATE_WHISPER_SERVER_BIN` in development.
//! - **The transcript:** whisper-server's JSON reply (`{"text": ...}`) to one in-memory request.
//!
//! whisper-server has no API key and answers every origin with `Access-Control-Allow-Origin: *`,
//! so a plain loopback port could be reached by a page in any browser on this machine. Two
//! controls stand in for a key ([`LaunchPlan`]): where the OS has unix sockets it listens on one
//! in a folder only this user can open, and on every OS all its routes sit under a random 256-bit
//! request path minted per launch, so `/inference`, `/load` and `/health` are 404 without it.
//! The request path is in argv, which other local users can read, so on unix the socket folder is
//! what keeps them out and there is no TCP fallback. On Windows (loopback TCP) the residual
//! exposure is to administrators: Windows hides other users' command lines from standard users.
//! It is never started with `--convert` (ffmpeg writes the audio to a temp file) or `--tmp-dir`,
//! and its static files come from an empty folder of ours. The audio goes in the request body
//! from memory; nothing is written to disk.

// The launch plan and the request are reached once the whisper-server bundle (L0 seam) and the
// microphone (after core #1328) land; until then only the tests call them.
#![cfg_attr(not(test), allow(dead_code))]

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;
use zeroize::Zeroizing;

/// A pinned whisper model file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WhisperPin {
    pub file: &'static str,
    pub size_bytes: u64,
    pub sha256: &'static str,
    pub hf_repo: &'static str,
    pub hf_revision: &'static str,
    pub license_spdx: &'static str,
}

/// The on-device model: whisper base (multilingual), q5_1 (Hugging Face tree, 2026-11-30).
pub const WHISPER_MODEL: WhisperPin = WhisperPin {
    file: "ggml-base-q5_1.bin",
    size_bytes: 59_707_625,
    sha256: "422f1ae452ade6f30a004d7e5c6a43195e4433bc370bf23fac9cc591f01a8898",
    hf_repo: "ggerganov/whisper.cpp",
    hf_revision: "5359861c739e955e79d9a303bcbc70fb988958b1",
    license_spdx: "MIT",
};

/// The longest transcript handed to the composer.
pub const MAX_TRANSCRIPT_CHARS: usize = 8_000;
/// The longest reply read from whisper-server.
const MAX_RESPONSE_BYTES: usize = 1024 * 1024;
/// How long one transcription may take (a 120 s utterance on a slow CPU).
const REQUEST_TIMEOUT: Duration = Duration::from_secs(180);
/// sun_path is 104 bytes on macOS and 108 on Linux; leave room for the terminator.
const MAX_SOCKET_PATH: usize = 100;

/// The download URL: the pinned commit, never a branch.
pub fn model_url() -> String {
    let m = WHISPER_MODEL;
    format!(
        "https://huggingface.co/{}/resolve/{}/{}",
        m.hf_repo, m.hf_revision, m.file
    )
}

/// The model folder of the voice dir.
pub fn model_dir(voice_dir: &Path) -> PathBuf {
    voice_dir.join("models")
}

/// The model path to launch with: verified against its pin (status record) AND its bytes hash to
/// the pin now, so a file replaced after its verify is never loaded.
pub fn launch_model(voice_dir: &Path) -> Option<PathBuf> {
    let dir = model_dir(voice_dir);
    let m = WHISPER_MODEL;
    crate::model::verified_sha256(&dir, m.file)
        .filter(|h| h.eq_ignore_ascii_case(m.sha256))
        .map(|_| dir.join(m.file))
        .filter(|p| super::model_companion::bytes_match(p, m.size_bytes, m.sha256))
}

/// Whether the pinned model is downloaded and its verify record matches the pin and its size,
/// without hashing 60 MB again (for the status the UI polls; [`launch_model`] re-hashes before a
/// launch).
pub fn model_recorded_verified(voice_dir: &Path) -> bool {
    let dir = model_dir(voice_dir);
    let m = WHISPER_MODEL;
    crate::model::verified_sha256(&dir, m.file).is_some_and(|h| h.eq_ignore_ascii_case(m.sha256))
        && std::fs::metadata(dir.join(m.file)).is_ok_and(|md| md.len() == m.size_bytes)
}

/// Download and verify the pinned model into the voice dir (`transport` serves the bytes;
/// production passes `UreqModelTransport::new(model_url())`).
pub fn download_model(
    voice_dir: &Path,
    transport: Box<dyn crate::model::ModelTransport>,
    on_progress: impl FnMut(u64, u64),
) -> Result<(), String> {
    let dir = model_dir(voice_dir);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let m = WHISPER_MODEL;
    crate::model::ModelManager::new(dir, transport, m.sha256.to_string(), m.size_bytes)
        .with_file(m.file.to_string())
        .download_and_verify(
            crate::model::ExistingFile::ResumeUnverified,
            || Ok(()),
            on_progress,
        )
        .map_err(|e| e.to_string())
}

// ── the binary ────────────────────────────────────────────────────────────────────────────────

/// The bundled binary's file name for a platform `exe_suffix`.
pub fn whisper_server_file_name(exe_suffix: &str) -> String {
    format!("whisper-server{exe_suffix}")
}

/// Where the bundled whisper-server sits under a resource dir: `whisper/whisper-server[.exe]`
/// (a resources folder, like `llama/`, so it can carry its ggml libraries beside it).
pub fn bundled_whisper_path(resources: &Path) -> PathBuf {
    resources
        .join("whisper")
        .join(whisper_server_file_name(std::env::consts::EXE_SUFFIX))
}

/// `CITRATE_WHISPER_SERVER_BIN` first (development), else the bundled binary; an honest error
/// when neither is present.
pub fn resolve_whisper_bin<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
) -> Result<PathBuf, String> {
    use tauri::Manager;
    let path = match std::env::var("CITRATE_WHISPER_SERVER_BIN") {
        Ok(p) => PathBuf::from(p),
        Err(_) => bundled_whisper_path(&app.path().resource_dir().map_err(|e| e.to_string())?),
    };
    if path.is_file() {
        Ok(path)
    } else {
        Err("the on-device speech engine is not part of this build".into())
    }
}

// ── the launch plan ───────────────────────────────────────────────────────────────────────────

/// Where whisper-server listens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Endpoint {
    /// A unix socket in a folder only this user can open.
    Unix(PathBuf),
    /// `127.0.0.1:<port>`.
    Tcp(u16),
}

/// One launch: where it listens, its secret request path and its empty static folder.
pub struct LaunchPlan {
    endpoint: Endpoint,
    prefix: Zeroizing<String>,
    public_dir: PathBuf,
}

/// The socket's file name.
const SOCK_NAME: &str = "whisper.sock";

/// Create `path` as a NEW folder only this user can open; an existing one (someone else's, in a
/// shared temp dir) is refused.
#[cfg(unix)]
fn fresh_private_dir(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::DirBuilderExt;
    std::fs::DirBuilder::new()
        .mode(0o700)
        .create(path)
        .map_err(|e| format!("prepare the speech engine: {e}"))
}

fn private_dir(path: &Path) -> Result<(), String> {
    std::fs::create_dir_all(path).map_err(|e| format!("prepare the speech engine: {e}"))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700))
            .map_err(|e| format!("prepare the speech engine: {e}"))?;
    }
    Ok(())
}

impl LaunchPlan {
    /// A plan under `run_dir` (the voice dir's `run/` in the app). On unix it is always a unix
    /// socket: in `run_dir/sock/`, or, when that path would not fit sun_path, in a fresh 0700
    /// folder this call creates under the system temp dir (never loopback TCP, because the request
    /// path rides in argv, which other local users can read). Elsewhere it is loopback `port`.
    pub fn new(run_dir: &Path, port: u16) -> Result<Self, String> {
        #[cfg(unix)]
        {
            let _ = port;
            let mut sock_dir = run_dir.join("sock");
            if sock_dir.join(SOCK_NAME).as_os_str().len() <= MAX_SOCKET_PATH {
                private_dir(&sock_dir)?;
            } else {
                let key = crate::serve::mint_api_key();
                sock_dir = std::env::temp_dir().join(format!("citrate-voice-{}", &key[..16]));
                fresh_private_dir(&sock_dir)?;
            }
            let sock = sock_dir.join(SOCK_NAME);
            if sock.as_os_str().len() > MAX_SOCKET_PATH {
                return Err("the speech engine's socket path is too long on this system".into());
            }
            let _ = std::fs::remove_file(&sock);
            Self::with_endpoint(run_dir, Endpoint::Unix(sock))
        }
        #[cfg(not(unix))]
        Self::with_endpoint(run_dir, Endpoint::Tcp(port))
    }

    fn with_endpoint(run_dir: &Path, endpoint: Endpoint) -> Result<Self, String> {
        let public_dir = run_dir.join("public");
        private_dir(&public_dir)?;
        if std::fs::read_dir(&public_dir)
            .map_err(|e| e.to_string())?
            .next()
            .is_some()
        {
            return Err("the speech engine's static folder is not empty".into());
        }
        let key = crate::serve::mint_api_key();
        Ok(Self {
            endpoint,
            prefix: Zeroizing::new(format!("/{}", key.as_str())),
            public_dir,
        })
    }

    #[cfg(test)]
    pub fn tcp_for_test(run_dir: &Path, port: u16) -> Result<Self, String> {
        Self::with_endpoint(run_dir, Endpoint::Tcp(port))
    }

    pub fn endpoint(&self) -> &Endpoint {
        &self.endpoint
    }

    /// `/<64 hex>`: every route of the server sits under it.
    pub fn secret_prefix(&self) -> &str {
        self.prefix.as_str()
    }

    /// The whisper-server argv (no audio, no secret beyond the per-launch request path).
    pub fn spawn_args(&self, model: &Path, threads: u32) -> Vec<String> {
        let (host, port) = match &self.endpoint {
            Endpoint::Unix(p) => (p.to_string_lossy().into_owned(), None),
            Endpoint::Tcp(port) => ("127.0.0.1".to_string(), Some(*port)),
        };
        let mut a = vec![
            "-m".into(),
            model.to_string_lossy().into_owned(),
            "--host".into(),
            host,
        ];
        if let Some(port) = port {
            a.extend(["--port".into(), port.to_string()]);
        }
        a.extend([
            "--request-path".into(),
            self.prefix.to_string(),
            "--public".into(),
            self.public_dir.to_string_lossy().into_owned(),
            "-t".into(),
            threads.max(1).to_string(),
            "-nt".into(),
        ]);
        a
    }
}

// ── the request ───────────────────────────────────────────────────────────────────────────────

/// A 16 kHz mono 16-bit PCM WAV of `pcm`, in memory.
pub fn wav_bytes(pcm: &[i16]) -> Zeroizing<Vec<u8>> {
    let data_len = (pcm.len() * 2) as u32;
    let rate = super::voice::CAPTURE_RATE_HZ;
    let mut w = Zeroizing::new(Vec::with_capacity(44 + pcm.len() * 2));
    w.extend_from_slice(b"RIFF");
    w.extend_from_slice(&(36 + data_len).to_le_bytes());
    w.extend_from_slice(b"WAVEfmt ");
    w.extend_from_slice(&16u32.to_le_bytes());
    w.extend_from_slice(&1u16.to_le_bytes()); // PCM
    w.extend_from_slice(&1u16.to_le_bytes()); // mono
    w.extend_from_slice(&rate.to_le_bytes());
    w.extend_from_slice(&(rate * 2).to_le_bytes());
    w.extend_from_slice(&2u16.to_le_bytes());
    w.extend_from_slice(&16u16.to_le_bytes());
    w.extend_from_slice(b"data");
    w.extend_from_slice(&data_len.to_le_bytes());
    for s in pcm {
        w.extend_from_slice(&s.to_le_bytes());
    }
    w
}

/// The multipart form whisper-server's `/inference` reads: the WAV, JSON reply, temperature 0
/// and the language (`auto` = detect).
pub fn multipart_body(wav: &[u8], boundary: &str, language: Option<&str>) -> Zeroizing<Vec<u8>> {
    let mut b = Zeroizing::new(Vec::with_capacity(wav.len() + 512));
    let field = |b: &mut Vec<u8>, name: &str, value: &str| {
        b.extend_from_slice(
            format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n")
                .as_bytes(),
        );
    };
    b.extend_from_slice(
        format!(
            "--{boundary}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"speech.wav\"\r\nContent-Type: audio/wav\r\n\r\n"
        )
        .as_bytes(),
    );
    b.extend_from_slice(wav);
    b.extend_from_slice(b"\r\n");
    field(&mut b, "response_format", "json");
    field(&mut b, "temperature", "0.0");
    field(&mut b, "language", language.unwrap_or("auto"));
    b.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    b
}

/// The body of a `200` reply with a `Content-Length` (or read to the close); anything else is an
/// error.
pub fn response_body(raw: &[u8]) -> Result<&[u8], String> {
    let bad = || "the speech engine sent a reply this app cannot read".to_string();
    let split = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(bad)?;
    let head = std::str::from_utf8(&raw[..split]).map_err(|_| bad())?;
    let mut lines = head.split("\r\n");
    let status = lines.next().ok_or_else(bad)?;
    if !status.starts_with("HTTP/1.") || status.split(' ').nth(1) != Some("200") {
        return Err(format!(
            "the speech engine refused the request ({})",
            status.split(' ').nth(1).unwrap_or("?")
        ));
    }
    let mut len = None;
    for l in lines {
        let (k, v) = l.split_once(':').ok_or_else(bad)?;
        if k.eq_ignore_ascii_case("transfer-encoding") {
            return Err(bad());
        }
        if k.eq_ignore_ascii_case("content-length") {
            len = Some(v.trim().parse::<usize>().map_err(|_| bad())?);
        }
    }
    let body = &raw[split + 4..];
    match len {
        Some(n) if n <= body.len() => Ok(&body[..n]),
        Some(_) => Err(bad()),
        None => Ok(body),
    }
}

/// The transcript in whisper-server's JSON reply: plain text, non-speech markers dropped,
/// whitespace collapsed, at most [`MAX_TRANSCRIPT_CHARS`].
pub fn parse_transcript(body: &[u8]) -> Result<String, String> {
    #[derive(serde::Deserialize)]
    struct Reply {
        text: String,
    }
    let r: Reply = serde_json::from_slice(body)
        .map_err(|_| "the speech engine could not transcribe that recording".to_string())?;
    let text = r.text.replace("[BLANK_AUDIO]", " ");
    let words: Vec<&str> = text
        .split(|c: char| c.is_whitespace() || c.is_control())
        .filter(|w| !w.is_empty())
        .collect();
    Ok(words.join(" ").chars().take(MAX_TRANSCRIPT_CHARS).collect())
}

fn exchange<S: Read + Write>(mut s: S, head: &[u8], body: &[u8]) -> Result<Vec<u8>, String> {
    let io = |e: std::io::Error| format!("the speech engine did not answer: {e}");
    s.write_all(head).map_err(io)?;
    s.write_all(body).map_err(io)?;
    s.flush().map_err(io)?;
    let mut out = Vec::new();
    s.take(MAX_RESPONSE_BYTES as u64 + 1)
        .read_to_end(&mut out)
        .map_err(io)?;
    if out.len() > MAX_RESPONSE_BYTES {
        return Err("the speech engine's reply is too large".into());
    }
    Ok(out)
}

/// Transcribe one utterance (16 kHz mono PCM) through the server `plan` launched.
pub fn transcribe(
    plan: &LaunchPlan,
    pcm: &[i16],
    language: Option<&str>,
) -> Result<String, String> {
    if pcm.is_empty() {
        return Err("nothing was recorded".into());
    }
    let wav = wav_bytes(pcm);
    let boundary = format!("citrate-{}", &crate::serve::mint_api_key()[..24]);
    let body = multipart_body(&wav, &boundary, language);
    let head = Zeroizing::new(format!(
        "POST {}/inference HTTP/1.1\r\nHost: localhost\r\nContent-Type: multipart/form-data; boundary={boundary}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        plan.secret_prefix(),
        body.len()
    ));
    let io = |e: std::io::Error| format!("the speech engine is not running: {e}");
    let raw = match plan.endpoint() {
        #[cfg(unix)]
        Endpoint::Unix(p) => {
            let s = std::os::unix::net::UnixStream::connect(p).map_err(io)?;
            s.set_read_timeout(Some(REQUEST_TIMEOUT)).map_err(io)?;
            s.set_write_timeout(Some(REQUEST_TIMEOUT)).map_err(io)?;
            exchange(s, head.as_bytes(), &body)?
        }
        #[cfg(not(unix))]
        Endpoint::Unix(_) => return Err("unix sockets are not available on this system".into()),
        Endpoint::Tcp(port) => {
            let addr = std::net::SocketAddr::from((std::net::Ipv4Addr::LOCALHOST, *port));
            let s =
                std::net::TcpStream::connect_timeout(&addr, Duration::from_secs(3)).map_err(io)?;
            s.set_read_timeout(Some(REQUEST_TIMEOUT)).map_err(io)?;
            s.set_write_timeout(Some(REQUEST_TIMEOUT)).map_err(io)?;
            exchange(s, head.as_bytes(), &body)?
        }
    };
    parse_transcript(response_body(&raw)?)
}
