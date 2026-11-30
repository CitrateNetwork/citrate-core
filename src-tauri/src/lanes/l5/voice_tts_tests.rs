//! L5-WP12 tests: system voices only (lead decision Q4). RED first (planset v060 L5-WP12):
//! `text_is_capped_at_MAX_SPOKEN_CHARS`, `persona_voice_id_falls_back_to_system`; the spec's
//! `provider_tts_refused_under_local_only` becomes `only_the_os_speech_service_is_ever_used`,
//! because Q4 leaves no provider or bundled engine in 0.6.0.

use super::voice_tts::*;
use std::path::PathBuf;

fn finder(have: &'static [&'static str]) -> impl Fn(&str) -> Option<PathBuf> {
    move |n: &str| have.contains(&n).then(|| PathBuf::from(format!("/fx/{n}")))
}

fn mac() -> TtsBackend {
    TtsBackend::MacSay {
        program: "/usr/bin/say".into(),
    }
}
fn win() -> TtsBackend {
    TtsBackend::WindowsSapi {
        program: "powershell.exe".into(),
    }
}
fn spd() -> TtsBackend {
    TtsBackend::SpeechDispatcher {
        program: "/usr/bin/spd-say".into(),
    }
}

#[test]
#[allow(non_snake_case)]
fn text_is_capped_at_MAX_SPOKEN_CHARS() {
    assert_eq!(
        MAX_SPOKEN_CHARS, 4_000,
        "the same bound as src/agent/speech.ts"
    );
    let long = "é".repeat(MAX_SPOKEN_CHARS + 10);
    assert_eq!(spoken_text(&long).chars().count(), MAX_SPOKEN_CHARS);
    assert_eq!(spoken_text("  a\u{0}b\u{1b}[31mc\n "), "a b [31mc");
}

#[test]
fn persona_voice_id_falls_back_to_system() {
    let voices = vec![
        SystemVoice {
            name: "Samantha".into(),
            lang: "en_US".into(),
        },
        SystemVoice {
            name: "Daniel".into(),
            lang: "en_GB".into(),
        },
    ];
    assert_eq!(
        resolve_voice(&voices, Some("Daniel"), Some("Samantha")),
        Some("Daniel")
    );
    assert_eq!(
        resolve_voice(&voices, Some("daniel"), None),
        Some("Daniel"),
        "case-insensitive"
    );
    // The persona's voice is not installed here: the member's default, then the system default.
    assert_eq!(
        resolve_voice(&voices, Some("Hermes Deep"), Some("Samantha")),
        Some("Samantha")
    );
    assert_eq!(
        resolve_voice(&voices, Some("Hermes Deep"), Some("Nobody")),
        None
    );
    assert_eq!(resolve_voice(&voices, None, None), None);
    assert_eq!(
        resolve_voice(&[], Some("Daniel"), None),
        None,
        "a name not listed is never passed on"
    );
}

#[test]
fn only_the_os_speech_service_is_ever_used() {
    assert!(matches!(
        detect("macos", finder(&["say"])),
        TtsBackend::MacSay { .. }
    ));
    assert!(matches!(
        detect("windows", finder(&["powershell.exe"])),
        TtsBackend::WindowsSapi { .. }
    ));
    assert!(matches!(
        detect("linux", finder(&["spd-say"])),
        TtsBackend::SpeechDispatcher { .. }
    ));
    // No service: an honest unavailable state with the reason, never a fallback engine.
    for os in ["macos", "windows", "linux", "freebsd"] {
        match detect(os, finder(&[])) {
            TtsBackend::Unavailable { reason } => assert!(!reason.is_empty()),
            other => panic!("{os}: {other:?}"),
        }
    }
    match detect("linux", finder(&["espeak", "piper"])) {
        TtsBackend::Unavailable { reason } => {
            assert!(reason.contains("speech-dispatcher"), "{reason}")
        }
        other => panic!("no speech-dispatcher: {other:?}"),
    }
}

#[test]
fn the_text_is_never_in_argv() {
    let secret = "the reply text";
    for b in [mac(), win(), spd()] {
        let i = speak_invocation(&b, Some("Daniel")).expect("speak");
        assert!(!i.args.iter().any(|a| a.contains(secret)), "{b:?}");
        assert!(!i.env.iter().any(|(_, v)| v.contains(secret)), "{b:?}");
    }
    assert_eq!(
        speak_invocation(&mac(), Some("Daniel")).expect("mac").args,
        ["-v", "Daniel", "-f", "-"]
    );
    assert_eq!(
        speak_invocation(&mac(), None).expect("mac").args,
        ["-f", "-"]
    );
    assert_eq!(
        speak_invocation(&spd(), Some("en-us")).expect("spd").args,
        ["-y", "en-us", "-e", "-w"]
    );
    // Windows: the voice name goes through the environment, never into the script.
    let w = speak_invocation(&win(), Some("Microsoft Zira Desktop")).expect("win");
    assert_eq!(
        w.env,
        vec![(
            "CITRATE_TTS_VOICE".to_string(),
            "Microsoft Zira Desktop".to_string()
        )]
    );
    assert!(!w.args.iter().any(|a| a.contains("Zira")));
    assert!(
        !w.args.iter().any(|a| a.eq_ignore_ascii_case("bypass")),
        "no execution-policy override"
    );
    assert!(speak_invocation(&TtsBackend::Unavailable { reason: "x".into() }, None).is_none());
}

#[test]
fn only_speech_dispatcher_needs_a_cancel_to_stop() {
    assert_eq!(stop_invocation(&spd()).expect("spd").args, ["-C"]);
    assert!(stop_invocation(&mac()).is_none());
    assert!(stop_invocation(&win()).is_none());
}

#[test]
fn voice_listings_parse_per_service() {
    let say = "Alex                en_US    # Most people recognize me by my voice.\n\
               Bad News            en_US    # The light you see at the end of the tunnel is the headlamp.\n\
               Amélie              fr_CA    # Bonjour, je m'appelle Amélie.\n\
               garbage line\n";
    let v = parse_voices(&mac(), say);
    assert_eq!(
        v.iter().map(|v| v.name.as_str()).collect::<Vec<_>>(),
        ["Alex", "Bad News", "Amélie"]
    );
    assert_eq!(v[2].lang, "fr_CA");

    let ps = "Microsoft David Desktop\ten-US\r\nMicrosoft Hedda Desktop\tde-DE\r\n\r\n";
    let v = parse_voices(&win(), ps);
    assert_eq!(v.len(), 2);
    assert_eq!(
        v[1],
        SystemVoice {
            name: "Microsoft Hedda Desktop".into(),
            lang: "de-DE".into()
        }
    );

    let l = "     NAME     LANGUAGE     VARIANT\n         Afrikaans          af        none\n  English (America)   en-US    none\n";
    let v = parse_voices(&spd(), l);
    assert_eq!(
        v.iter().map(|v| v.name.as_str()).collect::<Vec<_>>(),
        ["Afrikaans", "English (America)"]
    );

    // A name that could read as an option, a control character, or a duplicate is dropped.
    let bad = "-v                 en_US    # x\nA\u{7}b               en_US    # x\nAlex  en_US # x\nAlex  en_GB # y\n";
    assert_eq!(
        parse_voices(&mac(), bad),
        vec![SystemVoice {
            name: "Alex".into(),
            lang: "en_US".into()
        }]
    );
}

#[cfg(unix)]
#[test]
fn speaker_sends_the_text_on_stdin_and_stop_ends_it() {
    let dir = std::env::temp_dir().join(format!("ct-{:012x}", rand::random::<u64>()));
    std::fs::create_dir_all(&dir).expect("dir");
    let out = dir.join("heard.txt");
    // Fixture "services": one that records stdin, one that keeps speaking until it is stopped.
    let record = Invocation {
        program: "/bin/sh".into(),
        args: vec!["-c".into(), "cat > \"$HEARD\"".into()],
        env: vec![("HEARD".into(), out.to_string_lossy().into_owned())],
    };
    let sp = Speaker::default();
    sp.speak(&record, None, "Hello\u{0} there").expect("speak");
    let start = std::time::Instant::now();
    while sp.is_speaking() && start.elapsed() < std::time::Duration::from_secs(5) {
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
    assert_eq!(
        std::fs::read_to_string(&out).expect("heard"),
        "Hello  there"
    );
    assert!(
        sp.speak(&record, None, " \u{0} ").is_err(),
        "nothing to read"
    );

    let long = Invocation {
        program: "/bin/sh".into(),
        args: vec!["-c".into(), "cat >/dev/null; sleep 30".into()],
        env: vec![],
    };
    sp.speak(&long, None, "a long reply").expect("speak");
    assert!(sp.is_speaking());
    let t = std::time::Instant::now();
    sp.stop(None).expect("stop");
    assert!(!sp.is_speaking());
    assert!(
        t.elapsed() < std::time::Duration::from_secs(5),
        "Stop ends it at once"
    );
    // A new utterance replaces the one being spoken.
    sp.speak(&long, None, "one").expect("one");
    sp.speak(&long, None, "two").expect("two");
    sp.stop(None).expect("stop");
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn a_listing_that_hangs_is_cut_off() {
    let hang = Invocation {
        program: "/bin/sh".into(),
        args: vec!["-c".into(), "sleep 30".into()],
        env: vec![],
    };
    let t = std::time::Instant::now();
    assert!(run_list(&hang, std::time::Duration::from_millis(200)).is_err());
    assert!(t.elapsed() < std::time::Duration::from_secs(5));
    let ok = Invocation {
        program: "/bin/sh".into(),
        args: vec!["-c".into(), "printf 'Alex  en_US # x\\n'".into()],
        env: vec![],
    };
    assert_eq!(
        parse_voices(
            &mac(),
            &run_list(&ok, std::time::Duration::from_secs(5)).expect("list")
        )
        .len(),
        1
    );
}
