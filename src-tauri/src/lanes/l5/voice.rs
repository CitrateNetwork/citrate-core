//! L5-WP11 (planset v060, AR-E7.4, F-16): voice in, part b. The voice settings, the in-memory
//! push-to-talk buffer, the engine choice and the voice status the app shows.
//!
//! Data sources (Rule 7):
//! - **Settings:** `<app data>/voice/settings.json`, written only by [`voice_settings_set`]
//!   (webview only; no agent or MCP tool maps to it).
//! - **Local engine readiness:** the bundled `whisper-server` (`voice_stt::bundled_whisper_path`)
//!   and the pinned whisper model verified against its pin (`voice_stt::WHISPER_MODEL`).
//! - **Where speech may go:** the member's chat route (`chat_route`, `escalation/route.json`):
//!   under Local model only no audio is sent to a provider.
//! - **Provider speech to text:** not available in this build (it needs L1-REQ-2, the provider
//!   audio endpoint), and the status says so.
//! - **The microphone:** not read in this build. Native capture is wired only after core #1328
//!   (the release re-signs each sidecar without the app's audio-input entitlement), so the status
//!   reports [`MicAccess::NotInThisBuild`] and typing works everywhere.
//!
//! Audio never touches the disk: a session's samples live in one allocation sized to the cap
//! ([`MAX_UTTERANCE_SECS`], lead decision Q6) inside `Zeroizing`, so stop hands them on still
//! wrapped and cancel wipes them. The buffer never grows, so no reallocation leaves a copy.

// The capture session is reached once the microphone is wired (after core #1328); until then only
// the tests call it. The settings, status and model download commands are wired now.
#![cfg_attr(not(test), allow(dead_code))]

use crate::chat_route::ChatRoute;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use zeroize::Zeroizing;

/// The voice folder inside the app data dir.
pub const VOICE_DIR: &str = "voice";
/// The settings file inside it.
pub const SETTINGS_FILE: &str = "settings.json";
/// The longest utterance kept (lead decision Q6, 2026-11-30).
pub const MAX_UTTERANCE_SECS: u32 = 120;
/// Capture rate: whisper's own (16 kHz mono, signed 16-bit).
pub const CAPTURE_RATE_HZ: u32 = 16_000;
/// The cap in samples.
pub const MAX_UTTERANCE_SAMPLES: usize = (MAX_UTTERANCE_SECS * CAPTURE_RATE_HZ) as usize;
/// The longest system voice id stored.
pub const MAX_VOICE_ID_CHARS: usize = 200;
/// The settings file is read only up to this size (a larger one fails closed).
const MAX_SETTINGS_BYTES: u64 = 64 * 1024;

/// Which speech-to-text engine the member wants.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SttEngine {
    /// On-device first, then a connected provider (asking each time), else none.
    #[default]
    Auto,
    /// On-device only.
    Local,
    /// A connected provider only (asks each time).
    Provider,
    /// No voice input.
    Off,
}

/// The member's voice settings. A file that exists must name every field: only an ABSENT file
/// gets the default, so a damaged file never reads as the default.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct VoiceSettings {
    /// Push to talk in chat (flag `voice.ptt`; off keeps today's Web Speech dictation).
    pub push_to_talk: bool,
    pub stt_engine: SttEngine,
    /// The spoken language (ISO 639-1 or 639-3, lower case); unset = detect.
    pub language: Option<String>,
    /// L5-WP12: the system voice that reads replies aloud when the persona names none; unset = the
    /// system default voice.
    pub system_voice: Option<String>,
    #[serde(default)]
    pub changed_at_ms: Option<u64>,
}

impl VoiceSettings {
    /// What applies when the file cannot be read: no push to talk, never a provider.
    pub fn fail_closed() -> Self {
        Self {
            stt_engine: SttEngine::Local,
            ..Self::default()
        }
    }
}

/// The settings folder of `app data`.
pub fn voice_dir(app_data: &Path) -> PathBuf {
    app_data.join(VOICE_DIR)
}

/// Read the settings. Missing = the default. Unreadable, oversized or corrupt is an error.
pub fn load(dir: &Path) -> Result<VoiceSettings, String> {
    let path = dir.join(SETTINGS_FILE);
    match std::fs::metadata(&path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(VoiceSettings::default()),
        Err(_) => return Err("the voice settings could not be read".into()),
        Ok(m) if m.len() > MAX_SETTINGS_BYTES => {
            return Err("the voice settings file is too large to be valid".into())
        }
        Ok(_) => {}
    }
    let text =
        std::fs::read_to_string(&path).map_err(|_| "the voice settings could not be read")?;
    serde_json::from_str(&text)
        .map_err(|_| "the voice settings are not valid; set them again in Settings > Voice".into())
}

/// The settings that apply (a read error gives [`VoiceSettings::fail_closed`]).
pub fn effective(dir: &Path) -> VoiceSettings {
    load(dir).unwrap_or_else(|_| VoiceSettings::fail_closed())
}

fn clean(v: Option<String>) -> Option<String> {
    v.map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
}

fn valid_language(l: &str) -> bool {
    (2..=3).contains(&l.len()) && l.bytes().all(|b| b.is_ascii_lowercase())
}

/// Validate and store the settings; returns what was stored.
pub fn save(dir: &Path, s: VoiceSettings, now_ms: u64) -> Result<VoiceSettings, String> {
    if let Some(l) = &s.language {
        if !valid_language(l.trim()) {
            return Err("pick a language from the list, or Detect".into());
        }
    }
    let system_voice = clean(s.system_voice);
    if let Some(v) = &system_voice {
        if v.chars().count() > MAX_VOICE_ID_CHARS || v.chars().any(char::is_control) {
            return Err("that voice is not one this system lists".into());
        }
    }
    let stored = VoiceSettings {
        push_to_talk: s.push_to_talk,
        stt_engine: s.stt_engine,
        language: clean(s.language),
        system_voice,
        changed_at_ms: Some(now_ms),
    };
    let blob = serde_json::to_vec_pretty(&stored).map_err(|e| e.to_string())?;
    std::fs::create_dir_all(dir).map_err(|e| format!("save the voice settings: {e}"))?;
    crate::atomic_file::replace(&dir.join(SETTINGS_FILE), &blob)
        .map_err(|e| format!("save the voice settings: {e}"))?;
    Ok(stored)
}

// ── the engine choice ─────────────────────────────────────────────────────────────────────────

/// The engine an utterance goes to, or why there is none.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum EngineChoice {
    /// The bundled whisper-server on this device.
    Local,
    /// A connected provider's speech-to-text endpoint; the member is asked before each send.
    Provider,
    None {
        reason: String,
    },
}

impl EngineChoice {
    /// Lead decision Q7 (2026-11-30): provider voice ALWAYS asks in 0.6.0, even with an HIC-2
    /// budget. On-device speech never leaves the device, so it does not ask.
    pub fn asks_each_time(&self) -> bool {
        matches!(self, EngineChoice::Provider)
    }
}

const LOCAL_MISSING: &str = "the on-device speech model is not installed";
const PROVIDER_MISSING: &str = "no connected provider offers speech to text";
const LOCAL_ONLY: &str = "Local model only is on, so speech is never sent to a provider";

/// Local first, then a provider (never under Local model only), else none.
pub fn choose_engine(
    want: SttEngine,
    local_ready: bool,
    provider_ready: bool,
    route: ChatRoute,
) -> EngineChoice {
    let none = |r: &str| EngineChoice::None {
        reason: r.to_string(),
    };
    let provider = || match (route, provider_ready) {
        (ChatRoute::LocalOnly, _) => none(LOCAL_ONLY),
        (_, true) => EngineChoice::Provider,
        (_, false) => none(PROVIDER_MISSING),
    };
    match want {
        SttEngine::Off => none("voice input is off"),
        SttEngine::Local if local_ready => EngineChoice::Local,
        SttEngine::Local => none(LOCAL_MISSING),
        SttEngine::Provider => provider(),
        SttEngine::Auto if local_ready => EngineChoice::Local,
        SttEngine::Auto => match provider() {
            EngineChoice::None { reason } => none(&format!("{LOCAL_MISSING}, and {reason}")),
            p => p,
        },
    }
}

// ── the in-memory buffer ──────────────────────────────────────────────────────────────────────

/// What a push did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Push {
    /// Every frame was kept.
    Taken,
    /// The cap was reached; frames past it were dropped.
    Capped,
}

/// One utterance: samples at [`CAPTURE_RATE_HZ`] in one allocation sized to its cap.
pub struct Utterance {
    samples: Zeroizing<Vec<i16>>,
    cap: usize,
    capped: bool,
}

impl Utterance {
    pub fn new(cap_samples: usize) -> Self {
        Self {
            samples: Zeroizing::new(Vec::with_capacity(cap_samples)),
            cap: cap_samples,
            capped: false,
        }
    }

    pub fn push(&mut self, frames: &[i16]) -> Push {
        let room = self.cap - self.samples.len();
        let take = room.min(frames.len());
        self.samples.extend_from_slice(&frames[..take]);
        if take < frames.len() {
            self.capped = true;
        }
        if self.capped {
            Push::Capped
        } else {
            Push::Taken
        }
    }

    pub fn len(&self) -> usize {
        self.samples.len()
    }

    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }

    pub fn capacity(&self) -> usize {
        self.samples.capacity()
    }

    pub fn is_capped(&self) -> bool {
        self.capped
    }

    pub fn duration_ms(&self) -> u64 {
        self.samples.len() as u64 * 1000 / u64::from(CAPTURE_RATE_HZ)
    }

    /// The samples, still wrapped: they are wiped wherever the caller drops them.
    pub fn finish(self) -> Zeroizing<Vec<i16>> {
        self.samples
    }
}

/// The one capture session the app holds at a time.
#[derive(Default)]
pub struct CaptureSlot {
    inner: Mutex<SlotInner>,
}

#[derive(Default)]
struct SlotInner {
    next_id: u64,
    open: Option<(u64, Utterance)>,
}

impl CaptureSlot {
    fn lock(&self) -> Result<std::sync::MutexGuard<'_, SlotInner>, String> {
        self.inner
            .lock()
            .map_err(|_| "the microphone session is unavailable".to_string())
    }

    /// Open a session of at most `cap_samples`; refused while one is open.
    pub fn begin(&self, cap_samples: usize) -> Result<u64, String> {
        let mut g = self.lock()?;
        if g.open.is_some() {
            return Err("the microphone is already listening".into());
        }
        g.next_id += 1;
        let id = g.next_id;
        g.open = Some((id, Utterance::new(cap_samples)));
        Ok(id)
    }

    fn with_open<T>(&self, id: u64, f: impl FnOnce(&mut SlotInner) -> T) -> Result<T, String> {
        let mut g = self.lock()?;
        match &g.open {
            Some((open, _)) if *open == id => Ok(f(&mut g)),
            _ => Err("that microphone session has ended".into()),
        }
    }

    pub fn push(&self, id: u64, frames: &[i16]) -> Result<Push, String> {
        self.with_open(id, |g| match g.open.as_mut() {
            Some((_, u)) => u.push(frames),
            None => Push::Capped,
        })
    }

    /// End the session and hand its samples on (still wrapped).
    pub fn stop(&self, id: u64) -> Result<Zeroizing<Vec<i16>>, String> {
        self.with_open(id, |g| g.open.take().map(|(_, u)| u.finish()))?
            .ok_or_else(|| "that microphone session has ended".to_string())
    }

    /// End the session and wipe its samples.
    pub fn cancel(&self, id: u64) -> Result<(), String> {
        self.with_open(id, |g| drop(g.open.take()))
    }

    pub fn is_active(&self) -> bool {
        self.lock().map(|g| g.open.is_some()).unwrap_or(false)
    }
}

// ── the status ────────────────────────────────────────────────────────────────────────────────

/// Microphone access. The OS states (granted, denied, not determined, no device) are added with
/// native capture, after core #1328; this build reports only that capture is not in it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MicAccess {
    /// Native capture is not part of this build yet: typing works everywhere.
    NotInThisBuild,
}

/// The OS settings page where the member allows the microphone (`std::env::consts::OS`).
pub fn mic_settings_link(os: &str) -> Option<&'static str> {
    match os {
        "macos" => {
            Some("x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone")
        }
        "windows" => Some("ms-settings:privacy-microphone"),
        _ => None,
    }
}

/// What Settings > Voice and the mic button show.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct VoiceStatus {
    pub settings: VoiceSettings,
    pub settings_error: Option<String>,
    pub microphone: MicAccess,
    pub mic_settings_link: Option<&'static str>,
    pub local_binary_bundled: bool,
    pub local_model_file: &'static str,
    pub local_model_size_bytes: u64,
    pub local_model_verified: bool,
    pub provider_available: bool,
    pub engine: EngineChoice,
    pub asks_each_time: bool,
    pub max_utterance_secs: u32,
}

/// The status from its inputs (pure; the command reads them).
pub fn status_of(
    dir: &Path,
    local_binary_bundled: bool,
    local_model_verified: bool,
    route: ChatRoute,
) -> VoiceStatus {
    let (settings, settings_error) = match load(dir) {
        Ok(s) => (s, None),
        Err(e) => (VoiceSettings::fail_closed(), Some(e)),
    };
    // L1-REQ-2 (provider audio endpoints) is not in this build.
    let provider_available = false;
    let engine = choose_engine(
        settings.stt_engine,
        local_binary_bundled && local_model_verified,
        provider_available,
        route,
    );
    VoiceStatus {
        asks_each_time: engine.asks_each_time(),
        engine,
        settings,
        settings_error,
        microphone: MicAccess::NotInThisBuild,
        mic_settings_link: mic_settings_link(std::env::consts::OS),
        local_binary_bundled,
        local_model_file: super::voice_stt::WHISPER_MODEL.file,
        local_model_size_bytes: super::voice_stt::WHISPER_MODEL.size_bytes,
        local_model_verified,
        provider_available,
        max_utterance_secs: MAX_UTTERANCE_SECS,
    }
}

// ── commands ──────────────────────────────────────────────────────────────────────────────────

fn app_voice_dir(app: &tauri::AppHandle) -> Result<PathBuf, String> {
    use tauri::Manager;
    Ok(voice_dir(
        &app.path().app_data_dir().map_err(|e| e.to_string())?,
    ))
}

/// **Command, voice_status.** What Settings > Voice and the mic button show.
/// Data source: `voice/settings.json`, the bundled whisper-server, the pinned whisper model's
/// verify record and size, and the chat route (`escalation/route.json`).
#[tauri::command]
pub async fn voice_status(app: tauri::AppHandle) -> Result<VoiceStatus, String> {
    crate::blocking::off_main(move || {
        let dir = app_voice_dir(&app)?;
        let route = crate::chat_route::effective(&crate::chat_route::route_dir(&app)?);
        let bundled = super::voice_stt::resolve_whisper_bin(&app).is_ok();
        // The verify record and size, not a 60 MB re-hash per poll (the launch re-hashes).
        let verified = super::voice_stt::model_recorded_verified(&dir);
        Ok(status_of(&dir, bundled, verified, route))
    })
    .await
}

/// **Command, voice_settings_set.** Webview only; no agent or MCP tool maps here.
/// Data source: the member's choices from Settings > Voice, written to `voice/settings.json`.
#[tauri::command]
pub async fn voice_settings_set(
    app: tauri::AppHandle,
    settings: VoiceSettings,
) -> Result<VoiceSettings, String> {
    crate::blocking::off_main(move || {
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64);
        save(&app_voice_dir(&app)?, settings, now_ms)
    })
    .await
}

/// **Command, voice_model_download.** Download the pinned whisper model and verify it against
/// its pin.
/// Data source: Hugging Face at the pinned commit (`voice_stt::model_url`), checked against
/// `voice_stt::WHISPER_MODEL`.
#[tauri::command]
pub async fn voice_model_download(app: tauri::AppHandle) -> Result<VoiceStatus, String> {
    crate::blocking::off_main(move || {
        use super::voice_stt::{download_model, launch_model, model_url, WHISPER_MODEL};
        let dir = app_voice_dir(&app)?;
        let transport = Box::new(
            crate::model::UreqModelTransport::new(model_url())
                .with_expected_total(WHISPER_MODEL.size_bytes),
        );
        download_model(&dir, transport, |_, _| {})?;
        let verified = launch_model(&dir).is_some();
        if !verified {
            return Err("the speech model did not verify against its pinned checksum".into());
        }
        let route = crate::chat_route::effective(&crate::chat_route::route_dir(&app)?);
        let bundled = super::voice_stt::resolve_whisper_bin(&app).is_ok();
        Ok(status_of(&dir, bundled, verified, route))
    })
    .await
}
