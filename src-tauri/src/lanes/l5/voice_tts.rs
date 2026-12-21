//! L5-WP12 (planset v060, AR-E7.4): voice out on the system's own voices (lead decision Q4,
//! 2026-11-30: system voices only in 0.6.0; no Piper, no bundled TTS engine, no provider speech).
//!
//! Data sources (Rule 7):
//! - **The engine:** the OS speech service, found on this machine at run time:
//!   macOS `/usr/bin/say` (the system voices of AVSpeechSynthesizer), Windows PowerShell with
//!   `System.Speech` (SAPI), Linux `spd-say` (speech-dispatcher) where it is installed. Anything
//!   else is [`TtsBackend::Unavailable`] with the reason, and the app says so (typing and reading
//!   still work).
//! - **The voices:** what that service lists (`say -v ?`, `GetInstalledVoices()`, `spd-say -L`).
//! - **Which voice:** the persona's `tts_voice` (HUP-S3.7), else the member's
//!   `voice/settings.json` `systemVoice`, else the system default. A name the service does not list
//!   falls back to the system default; it is never passed on.
//!
//! The reply text reaches the speech service only on its stdin, never in argv (another local
//! user can read a process's argv) and never in a file. At most [`MAX_SPOKEN_CHARS`] are spoken.
//! One utterance at a time: a new one stops the last, and Stop ends it at once.

use serde::Serialize;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;

/// Longest text spoken per reply (the same bound as `src/agent/speech.ts`).
pub const MAX_SPOKEN_CHARS: usize = 4_000;
/// The longest voice list read from the service.
const MAX_VOICES: usize = 512;

/// The PowerShell program for Windows: the voice name comes from the environment and the text
/// from stdin, so neither is ever parsed as script.
const PS_SPEAK: &str = "Add-Type -AssemblyName System.Speech; \
$s = New-Object System.Speech.Synthesis.SpeechSynthesizer; \
if ($env:CITRATE_TTS_VOICE) { $s.SelectVoice($env:CITRATE_TTS_VOICE) }; \
[Console]::InputEncoding = [System.Text.Encoding]::UTF8; \
$s.Speak([Console]::In.ReadToEnd())";
const PS_LIST: &str = "Add-Type -AssemblyName System.Speech; \
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8; \
(New-Object System.Speech.Synthesis.SpeechSynthesizer).GetInstalledVoices() | \
Where-Object { $_.Enabled } | ForEach-Object { $_.VoiceInfo.Name + \"`t\" + $_.VoiceInfo.Culture.Name }";

/// The speech service on this machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase", tag = "kind")]
pub enum TtsBackend {
    MacSay { program: PathBuf },
    WindowsSapi { program: PathBuf },
    SpeechDispatcher { program: PathBuf },
    Unavailable { reason: String },
}

/// Find the service for `os` (`std::env::consts::OS`); `find` looks a program up (on PATH in
/// the app, a fixture in tests).
pub fn detect(os: &str, find: impl Fn(&str) -> Option<PathBuf>) -> TtsBackend {
    let missing = |r: &str| TtsBackend::Unavailable {
        reason: r.to_string(),
    };
    match os {
        "macos" => match find("say") {
            Some(program) => TtsBackend::MacSay { program },
            None => missing("the macOS speech command (say) is missing"),
        },
        "windows" => match find("powershell.exe").or_else(|| find("powershell")) {
            Some(program) => TtsBackend::WindowsSapi { program },
            None => missing(
                "Windows PowerShell is not available, so the system voices cannot be reached",
            ),
        },
        "linux" => match find("spd-say") {
            Some(program) => TtsBackend::SpeechDispatcher { program },
            None => missing(
                "no speech service is installed (install speech-dispatcher to hear replies)",
            ),
        },
        _ => missing("this system has no speech service the app can use"),
    }
}

/// A program on PATH (the app's lookup for [`detect`]).
pub fn find_on_path(name: &str) -> Option<PathBuf> {
    if name == "say" {
        let p = PathBuf::from("/usr/bin/say");
        return p.is_file().then_some(p);
    }
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|d| d.join(name))
        .find(|p| p.is_file())
}

/// One installed system voice.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemVoice {
    pub name: String,
    pub lang: String,
}

/// One command to run: the program, its argv (never the text) and its environment additions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Invocation {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
}

fn inv(program: &Path, args: &[&str], env: Vec<(String, String)>) -> Invocation {
    Invocation {
        program: program.to_path_buf(),
        args: args.iter().map(|a| a.to_string()).collect(),
        env,
    }
}

fn ps_args(script: &str) -> Vec<&str> {
    vec!["-NoProfile", "-NonInteractive", "-Command", script]
}

/// How to list the voices.
pub fn list_invocation(b: &TtsBackend) -> Option<Invocation> {
    match b {
        TtsBackend::MacSay { program } => Some(inv(program, &["-v", "?"], vec![])),
        TtsBackend::WindowsSapi { program } => Some(inv(program, &ps_args(PS_LIST), vec![])),
        TtsBackend::SpeechDispatcher { program } => Some(inv(program, &["-L"], vec![])),
        TtsBackend::Unavailable { .. } => None,
    }
}

/// How to speak with `voice` (a name [`resolve_voice`] returned); the text goes to stdin.
pub fn speak_invocation(b: &TtsBackend, voice: Option<&str>) -> Option<Invocation> {
    match b {
        TtsBackend::MacSay { program } => {
            let mut i = inv(program, &["-f", "-"], vec![]);
            if let Some(v) = voice {
                i.args.splice(0..0, ["-v".to_string(), v.to_string()]);
            }
            Some(i)
        }
        TtsBackend::WindowsSapi { program } => {
            let env = voice
                .map(|v| vec![("CITRATE_TTS_VOICE".into(), v.into())])
                .unwrap_or_default();
            Some(inv(program, &ps_args(PS_SPEAK), env))
        }
        TtsBackend::SpeechDispatcher { program } => {
            // -e: read the text from stdin; -w: return when it has been spoken.
            let mut i = inv(program, &["-e", "-w"], vec![]);
            if let Some(v) = voice {
                i.args.splice(0..0, ["-y".to_string(), v.to_string()]);
            }
            Some(i)
        }
        TtsBackend::Unavailable { .. } => None,
    }
}

/// What also has to run to stop speech at once (speech-dispatcher keeps speaking after its client
/// exits; `say` and PowerShell stop with their process).
pub fn stop_invocation(b: &TtsBackend) -> Option<Invocation> {
    match b {
        TtsBackend::SpeechDispatcher { program } => Some(inv(program, &["-C"], vec![])),
        _ => None,
    }
}

fn clean_field(s: &str) -> Option<String> {
    let t = s.trim();
    (!t.is_empty() && !t.chars().any(char::is_control) && !t.starts_with('-'))
        .then(|| t.chars().take(super::voice::MAX_VOICE_ID_CHARS).collect())
}

/// The voices in the service's listing.
pub fn parse_voices(b: &TtsBackend, stdout: &str) -> Vec<SystemVoice> {
    let mut out: Vec<SystemVoice> = Vec::new();
    for line in stdout.lines() {
        let v = match b {
            // "Alex                en_US    # Most people recognize me by my voice."
            TtsBackend::MacSay { .. } => line.split_once('#').and_then(|(head, _)| {
                let head = head.trim_end();
                let (name, lang) = head.rsplit_once(char::is_whitespace)?;
                Some((name.trim().to_string(), lang.to_string()))
            }),
            // "<name>\t<culture>"
            TtsBackend::WindowsSapi { .. } => line
                .split_once('\t')
                .map(|(n, l)| (n.to_string(), l.to_string())),
            // "NAME   LANGUAGE   VARIANT" header, then "<name words>   <lang>   <variant>"
            TtsBackend::SpeechDispatcher { .. } => {
                let words: Vec<&str> = line.split_whitespace().collect();
                if words.len() < 3 || words[0] == "NAME" {
                    None
                } else {
                    let n = words.len();
                    Some((words[..n - 2].join(" "), words[n - 2].to_string()))
                }
            }
            TtsBackend::Unavailable { .. } => None,
        };
        let Some((name, lang)) = v else { continue };
        let (Some(name), Some(lang)) = (clean_field(&name), clean_field(&lang)) else {
            continue;
        };
        if !out.iter().any(|o| o.name == name) {
            out.push(SystemVoice { name, lang });
        }
        if out.len() >= MAX_VOICES {
            break;
        }
    }
    out
}

/// The voice to speak with: the persona's, else the member's default, else the system default
/// (None). A name the service does not list is never passed on.
pub fn resolve_voice<'a>(
    voices: &'a [SystemVoice],
    persona: Option<&str>,
    member_default: Option<&str>,
) -> Option<&'a str> {
    let find = |want: Option<&str>| {
        let w = want?.trim();
        voices
            .iter()
            .find(|v| v.name == w)
            .or_else(|| voices.iter().find(|v| v.name.eq_ignore_ascii_case(w)))
            .map(|v| v.name.as_str())
    };
    find(persona).or_else(|| find(member_default))
}

/// The text handed to the service: control characters dropped, at most [`MAX_SPOKEN_CHARS`].
pub fn spoken_text(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .take(MAX_SPOKEN_CHARS)
        .collect::<String>()
        .trim()
        .to_string()
}

// ── the one utterance being spoken ────────────────────────────────────────────────────────────

/// The speaking process, if any.
#[derive(Default)]
pub struct Speaker {
    child: Mutex<Option<Child>>,
}

fn spawn(i: &Invocation, stdin: Stdio) -> std::io::Result<Child> {
    let mut c = Command::new(&i.program);
    c.args(&i.args)
        .stdin(stdin)
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    for (k, v) in &i.env {
        c.env(k, v);
    }
    crate::subprocess::no_console_window(&mut c);
    c.spawn()
}

impl Speaker {
    /// Stop whatever is being spoken (its process is killed and reaped), then run `stop`
    /// (speech-dispatcher's cancel) when the service needs it.
    pub fn stop(&self, stop: Option<&Invocation>) -> Result<(), String> {
        let mut g = self
            .child
            .lock()
            .map_err(|_| "speech is unavailable".to_string())?;
        if let Some(mut c) = g.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        if let Some(s) = stop {
            if let Ok(mut c) = spawn(s, Stdio::null()) {
                let _ = c.wait();
            }
        }
        Ok(())
    }

    /// Speak `text` with `speak` (stopping the last utterance first).
    pub fn speak(
        &self,
        speak: &Invocation,
        stop: Option<&Invocation>,
        text: &str,
    ) -> Result<(), String> {
        let text = spoken_text(text);
        if text.is_empty() {
            return Err("nothing to read".into());
        }
        self.stop(stop)?;
        let mut child = spawn(speak, Stdio::piped())
            .map_err(|e| format!("the system voice did not start: {e}"))?;
        let mut stdin = child.stdin.take().ok_or("the system voice did not start")?;
        if let Err(e) = stdin.write_all(text.as_bytes()) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(format!("the system voice did not start: {e}"));
        }
        drop(stdin);
        let mut g = self
            .child
            .lock()
            .map_err(|_| "speech is unavailable".to_string())?;
        *g = Some(child);
        Ok(())
    }

    /// Whether an utterance is still being spoken (a finished process is reaped here).
    pub fn is_speaking(&self) -> bool {
        let Ok(mut g) = self.child.lock() else {
            return false;
        };
        match g.as_mut().map(Child::try_wait) {
            Some(Ok(None)) => true,
            Some(_) => {
                *g = None;
                false
            }
            None => false,
        }
    }
}

/// Run the voice listing, at most `deadline` and [`MAX_LIST_BYTES`] of output; a service that
/// does not answer in time lists nothing.
pub fn run_list(i: &Invocation, deadline: std::time::Duration) -> Result<String, String> {
    use std::io::Read;
    let mut c = Command::new(&i.program);
    c.args(&i.args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    crate::subprocess::no_console_window(&mut c);
    let mut child = c
        .spawn()
        .map_err(|e| format!("the system voices could not be listed: {e}"))?;
    let out = child
        .stdout
        .take()
        .ok_or("the system voices could not be listed")?;
    let reader = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = out.take(MAX_LIST_BYTES as u64).read_to_end(&mut buf);
        buf
    });
    let start = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if start.elapsed() < deadline => {
                std::thread::sleep(std::time::Duration::from_millis(20))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("the system voices did not answer in time".into());
            }
        }
    }
    let buf = reader
        .join()
        .map_err(|_| "the system voices could not be listed")?;
    Ok(String::from_utf8_lossy(&buf).into_owned())
}

/// The longest voice listing read.
const MAX_LIST_BYTES: usize = 256 * 1024;
/// How long the listing may take (PowerShell starts slowly).
const LIST_DEADLINE: std::time::Duration = std::time::Duration::from_secs(10);

// ── app state and commands ────────────────────────────────────────────────────────────────────

/// Managed state: the backend found at start-up, the voices it listed (read once per run) and the
/// utterance being spoken.
#[derive(Default)]
pub struct TtsState {
    voices: Mutex<Option<Vec<SystemVoice>>>,
    pub speaker: Speaker,
}

impl TtsState {
    /// The voices of `b`, listed once per run (an error lists none and is retried next time).
    pub fn voices(&self, b: &TtsBackend) -> Vec<SystemVoice> {
        if let Ok(g) = self.voices.lock() {
            if let Some(v) = g.as_ref() {
                return v.clone();
            }
        }
        let Some(i) = list_invocation(b) else {
            return Vec::new();
        };
        match run_list(&i, LIST_DEADLINE) {
            Ok(out) => {
                let v = parse_voices(b, &out);
                if let Ok(mut g) = self.voices.lock() {
                    *g = Some(v.clone());
                }
                v
            }
            Err(_) => Vec::new(),
        }
    }
}

/// The backend on this machine.
pub fn this_backend() -> TtsBackend {
    detect(std::env::consts::OS, find_on_path)
}

/// What Settings > Voice and the read-aloud control show.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TtsStatus {
    pub backend: TtsBackend,
    pub voices: Vec<SystemVoice>,
    /// The member's default system voice when it is installed here; null = the system default.
    pub default_voice: Option<String>,
    pub speaking: bool,
    pub max_spoken_chars: usize,
}

/// What [`voice_speak`] did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SpeakOutcome {
    /// The voice that speaks; null = the system default.
    pub voice: Option<String>,
}

fn member_default(app: &tauri::AppHandle) -> Option<String> {
    use tauri::Manager;
    let dir = super::voice::voice_dir(&app.path().app_data_dir().ok()?);
    super::voice::effective(&dir).system_voice
}

fn state(app: &tauri::AppHandle) -> Result<tauri::State<'_, TtsState>, String> {
    use tauri::Manager;
    app.try_state::<TtsState>()
        .ok_or_else(|| "internal: speech state unavailable".to_string())
}

/// **Command, voice_tts_status.** The system speech service and its voices.
/// Data source: the OS speech service found on this machine (`say`, PowerShell System.Speech or
/// `spd-say`) and its voice listing; the member's `voice/settings.json` default voice.
#[tauri::command]
pub async fn voice_tts_status(app: tauri::AppHandle) -> Result<TtsStatus, String> {
    crate::blocking::off_main(move || {
        let st = state(&app)?;
        let backend = this_backend();
        let voices = st.voices(&backend);
        let want = member_default(&app);
        let default_voice = resolve_voice(&voices, None, want.as_deref()).map(str::to_string);
        Ok(TtsStatus {
            speaking: st.speaker.is_speaking(),
            backend,
            voices,
            default_voice,
            max_spoken_chars: MAX_SPOKEN_CHARS,
        })
    })
    .await
}

/// **Command, voice_speak.** Read `text` aloud with the persona's voice, else the member's
/// default, else the system default; stops whatever is being read first.
/// Data source: the reply text from the webview (on the service's stdin only), the OS speech
/// service and its voice listing, and `voice/settings.json`.
#[tauri::command]
pub async fn voice_speak(
    app: tauri::AppHandle,
    text: String,
    persona_voice: Option<String>,
) -> Result<SpeakOutcome, String> {
    crate::blocking::off_main(move || {
        let st = state(&app)?;
        let backend = this_backend();
        if let TtsBackend::Unavailable { reason } = &backend {
            return Err(reason.clone());
        }
        let voices = st.voices(&backend);
        let want = member_default(&app);
        let voice =
            resolve_voice(&voices, persona_voice.as_deref(), want.as_deref()).map(str::to_string);
        let speak = speak_invocation(&backend, voice.as_deref()).ok_or("speech is unavailable")?;
        st.speaker
            .speak(&speak, stop_invocation(&backend).as_ref(), &text)?;
        Ok(SpeakOutcome { voice })
    })
    .await
}

/// **Command, voice_stop.** Stop reading aloud at once.
/// Data source: the speaking process this app started (and speech-dispatcher's queue on Linux).
#[tauri::command]
pub async fn voice_stop(app: tauri::AppHandle) -> Result<(), String> {
    crate::blocking::off_main(move || {
        let st = state(&app)?;
        st.speaker.stop(stop_invocation(&this_backend()).as_ref())
    })
    .await
}
