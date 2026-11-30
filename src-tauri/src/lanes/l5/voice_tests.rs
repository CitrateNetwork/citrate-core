//! L5-WP11b tests: the voice settings, the in-memory push-to-talk buffer and the engine choice.
//! RED first (planset v060 L5-WP11 RED list): `ptt_buffer_is_zeroized_on_stop_and_cancel`,
//! `max_utterance_is_capped`, `no_file_is_written`, `engine_order_local_then_provider_then_none`,
//! `provider_refused_under_local_only`.

use super::voice::*;
use crate::chat_route::ChatRoute;
use zeroize::Zeroizing;

/// A temp dir removed when dropped.
pub(super) struct Tmp(std::path::PathBuf);
impl Tmp {
    pub(super) fn path(&self) -> &std::path::Path {
        &self.0
    }
}
impl Drop for Tmp {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn tmp() -> Tmp {
    let n: u64 = rand::random();
    // Short names: the unix socket path must fit in sun_path.
    let d = std::env::temp_dir().join(format!("cv-{n:012x}"));
    std::fs::create_dir_all(&d).expect("tmp");
    Tmp(d)
}

/// Every file under `dir`, recursively.
fn files_under(dir: &std::path::Path) -> Vec<std::path::PathBuf> {
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(dir) else {
        return out;
    };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            out.extend(files_under(&p));
        } else {
            out.push(p);
        }
    }
    out
}

// ── the cap (lead decision Q6: 120 s) ──────────────────────────────────────────────────────────

#[test]
fn max_utterance_is_capped() {
    assert_eq!(MAX_UTTERANCE_SECS, 120);
    assert_eq!(CAPTURE_RATE_HZ, 16_000);
    assert_eq!(MAX_UTTERANCE_SAMPLES, 120 * 16_000);
    let mut u = Utterance::new(10);
    assert!(u.is_empty());
    assert_eq!(u.push(&[1, 2, 3, 4]), Push::Taken);
    assert_eq!(u.push(&[5, 6, 7, 8, 9, 10, 11, 12]), Push::Capped);
    assert_eq!(u.len(), 10);
    assert!(u.is_capped());
    // Once capped, nothing more is kept.
    assert_eq!(u.push(&[13]), Push::Capped);
    let pcm = u.finish();
    assert_eq!(&pcm[..], &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10]);
}

#[test]
fn utterance_duration_is_reported_from_the_sample_count() {
    let mut u = Utterance::new(MAX_UTTERANCE_SAMPLES);
    u.push(&vec![0i16; CAPTURE_RATE_HZ as usize / 2]);
    assert_eq!(u.duration_ms(), 500);
}

// ── zeroize: one allocation, held in Zeroizing, gone after stop or cancel ──────────────────────

#[test]
fn ptt_buffer_is_zeroized_on_stop_and_cancel() {
    // The buffer is sized to the cap up front and never grows, so no reallocation leaves an
    // un-wiped copy of the audio behind; the whole allocation is then wiped by `Zeroizing`.
    let mut u = Utterance::new(1_000);
    let cap = u.capacity();
    assert!(cap >= 1_000);
    for _ in 0..50 {
        u.push(&[7i16; 64]);
    }
    assert_eq!(
        u.capacity(),
        cap,
        "the buffer reallocated: an old copy would not be wiped"
    );
    let pcm: Zeroizing<Vec<i16>> = u.finish();
    assert_eq!(pcm.len(), 1_000);

    // Through the slot: stop hands the audio back in Zeroizing and empties the slot; cancel drops
    // it (wiped) and empties the slot.
    let slot = CaptureSlot::default();
    let id = slot.begin(1_000).expect("first session");
    slot.push(id, &[3i16; 10]).expect("push");
    let got: Zeroizing<Vec<i16>> = slot.stop(id).expect("stop");
    assert_eq!(got.len(), 10);
    assert!(!slot.is_active());

    let id2 = slot.begin(1_000).expect("second session");
    slot.push(id2, &[3i16; 10]).expect("push");
    slot.cancel(id2).expect("cancel");
    assert!(!slot.is_active());
    assert!(
        slot.stop(id2).is_err(),
        "a cancelled session has nothing left to hand back"
    );
}

#[test]
fn one_capture_session_at_a_time_and_ids_are_not_reused() {
    let slot = CaptureSlot::default();
    let a = slot.begin(100).expect("begin");
    assert!(
        slot.begin(100).is_err(),
        "a second session while one is open"
    );
    assert!(
        slot.push(a + 1, &[1]).is_err(),
        "a stale or foreign id is refused"
    );
    slot.cancel(a).expect("cancel");
    let b = slot.begin(100).expect("begin again");
    assert_ne!(a, b);
    assert!(
        slot.stop(a).is_err(),
        "the old id never reaches the new session"
    );
}

#[test]
fn no_file_is_written() {
    // A whole session (begin, frames past the cap, stop and cancel) touches no file: the audio
    // lives only in memory. The settings write is the only file this module creates.
    let dir = tmp();
    let slot = CaptureSlot::default();
    let id = slot.begin(MAX_UTTERANCE_SAMPLES).expect("begin");
    for _ in 0..200 {
        slot.push(id, &vec![1i16; CAPTURE_RATE_HZ as usize])
            .expect("push");
    }
    let pcm = slot.stop(id).expect("stop");
    assert_eq!(pcm.len(), MAX_UTTERANCE_SAMPLES);
    let id = slot.begin(16).expect("begin");
    slot.cancel(id).expect("cancel");
    assert!(files_under(dir.path()).is_empty());
    let _ = load(dir.path());
    assert!(
        files_under(dir.path()).is_empty(),
        "reading the settings writes nothing"
    );
}

// ── the engine order and the local-only refusal ────────────────────────────────────────────────

#[test]
fn engine_order_local_then_provider_then_none() {
    let ask = ChatRoute::AskFirst;
    assert_eq!(
        choose_engine(SttEngine::Auto, true, true, ask),
        EngineChoice::Local
    );
    assert_eq!(
        choose_engine(SttEngine::Auto, false, true, ask),
        EngineChoice::Provider
    );
    assert!(matches!(
        choose_engine(SttEngine::Auto, false, false, ask),
        EngineChoice::None { .. }
    ));
    assert_eq!(
        choose_engine(SttEngine::Local, true, true, ask),
        EngineChoice::Local
    );
    assert!(matches!(
        choose_engine(SttEngine::Local, false, true, ask),
        EngineChoice::None { .. }
    ));
    assert_eq!(
        choose_engine(SttEngine::Provider, true, true, ask),
        EngineChoice::Provider
    );
    assert!(matches!(
        choose_engine(SttEngine::Off, true, true, ask),
        EngineChoice::None { .. }
    ));
}

#[test]
fn provider_refused_under_local_only() {
    let lo = ChatRoute::LocalOnly;
    match choose_engine(SttEngine::Provider, true, true, lo) {
        EngineChoice::None { reason } => assert!(reason.contains("Local model only"), "{reason}"),
        other => panic!("provider speech under Local model only: {other:?}"),
    }
    // Auto never falls through to a provider under Local model only.
    assert!(matches!(
        choose_engine(SttEngine::Auto, false, true, lo),
        EngineChoice::None { .. }
    ));
    assert_eq!(
        choose_engine(SttEngine::Auto, true, true, lo),
        EngineChoice::Local
    );
}

#[test]
fn provider_speech_always_asks() {
    // Lead decision Q7: provider voice always asks in 0.6.0, even with an HIC-2 budget.
    assert!(EngineChoice::Provider.asks_each_time());
    assert!(!EngineChoice::Local.asks_each_time());
}

// ── settings ───────────────────────────────────────────────────────────────────────────────────

#[test]
fn settings_default_off_and_round_trip() {
    let dir = tmp();
    let s = load(dir.path()).expect("missing file is the default");
    assert_eq!(s, VoiceSettings::default());
    assert!(
        !s.push_to_talk,
        "flag voice.ptt: off keeps today's dictation"
    );
    assert_eq!(s.stt_engine, SttEngine::Auto);
    let want = VoiceSettings {
        push_to_talk: true,
        stt_engine: SttEngine::Local,
        language: Some("de".into()),
        system_voice: Some("com.apple.voice.compact.en-GB.Daniel".into()),
        changed_at_ms: None,
    };
    let saved = save(dir.path(), want.clone(), 42).expect("save");
    assert_eq!(saved.changed_at_ms, Some(42));
    let back = load(dir.path()).expect("load");
    assert_eq!(
        back,
        VoiceSettings {
            changed_at_ms: Some(42),
            ..want
        }
    );
}

#[test]
fn corrupt_settings_fail_closed() {
    let dir = tmp();
    std::fs::write(dir.path().join(SETTINGS_FILE), b"{not json").expect("write");
    assert!(load(dir.path()).is_err());
    let eff = effective(dir.path());
    assert!(!eff.push_to_talk);
    assert_eq!(
        eff.stt_engine,
        SttEngine::Local,
        "a read error never widens to a provider"
    );
    // An existing file that names nothing is damage, not the default.
    std::fs::write(dir.path().join(SETTINGS_FILE), b"{}").expect("write");
    assert!(load(dir.path()).is_err());
}

#[test]
fn settings_validation() {
    let dir = tmp();
    let base = VoiceSettings::default();
    for bad in ["", "english", "EN", "e1", "../x"] {
        let s = VoiceSettings {
            language: Some(bad.into()),
            ..base.clone()
        };
        assert!(save(dir.path(), s, 1).is_err(), "language {bad:?}");
    }
    for ok in ["en", "pt", "yue"] {
        let s = VoiceSettings {
            language: Some(ok.into()),
            ..base.clone()
        };
        assert!(save(dir.path(), s, 1).is_ok(), "language {ok:?}");
    }
    let long = "v".repeat(MAX_VOICE_ID_CHARS + 1);
    let s = VoiceSettings {
        system_voice: Some(long),
        ..base.clone()
    };
    assert!(save(dir.path(), s, 1).is_err());
    let s = VoiceSettings {
        system_voice: Some("a\u{0}b".into()),
        ..base.clone()
    };
    assert!(save(dir.path(), s, 1).is_err());
    // Blank optional fields are stored as unset.
    let s = VoiceSettings {
        system_voice: Some("  ".into()),
        ..base
    };
    assert_eq!(save(dir.path(), s, 1).expect("save").system_voice, None);
}

// ── the OS microphone settings link ────────────────────────────────────────────────────────────

#[test]
fn microphone_settings_link_per_os() {
    assert_eq!(
        mic_settings_link("macos"),
        Some("x-apple.systempreferences:com.apple.preference.security?Privacy_Microphone")
    );
    assert_eq!(
        mic_settings_link("windows"),
        Some("ms-settings:privacy-microphone")
    );
    assert_eq!(mic_settings_link("linux"), None, "Linux: report only");
}
