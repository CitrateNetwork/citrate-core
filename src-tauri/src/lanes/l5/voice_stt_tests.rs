//! L5-WP11b tests: the whisper-server launch plan, the in-memory request and the transcript.
//! RED first (planset v060 L5-WP11): `whisper_server_loopback_and_key`,
//! `transcript_is_plain_text_capped`.

use super::voice_stt::*;
use std::io::{Read, Write};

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

fn arg_after<'a>(args: &'a [String], flag: &str) -> Option<&'a str> {
    args.iter()
        .position(|a| a == flag)
        .and_then(|i| args.get(i + 1))
        .map(String::as_str)
}

#[test]
fn whisper_model_pin_is_the_mit_base_q5_1_at_a_commit() {
    let m = WHISPER_MODEL;
    assert_eq!(m.file, "ggml-base-q5_1.bin");
    assert_eq!(m.size_bytes, 59_707_625);
    assert_eq!(m.sha256.len(), 64);
    assert_eq!(m.hf_repo, "ggerganov/whisper.cpp");
    assert_eq!(m.hf_revision.len(), 40, "a commit, never a branch");
    assert_eq!(m.license_spdx, "MIT");
    assert_eq!(
        model_url(),
        format!(
            "https://huggingface.co/ggerganov/whisper.cpp/resolve/{}/ggml-base-q5_1.bin",
            m.hf_revision
        )
    );
}

#[test]
fn whisper_server_loopback_and_key() {
    // whisper-server has no API key and answers every origin with Access-Control-Allow-Origin: *,
    // so a page in any browser could reach a plain loopback port. Two controls stand in for a
    // key: a unix socket in a private folder where the OS has them, and on every OS a random
    // 256-bit request path, without which every route (inference, /load, /health) is a 404.
    let dir = tmp();
    let plan = LaunchPlan::new(dir.path(), 18_123).expect("plan");
    assert_eq!(plan.secret_prefix().len(), 1 + 64, "/<64 hex>");
    assert!(plan.secret_prefix()[1..]
        .bytes()
        .all(|b| b.is_ascii_hexdigit()));
    let other = LaunchPlan::new(dir.path(), 18_123).expect("plan");
    assert_ne!(
        plan.secret_prefix(),
        other.secret_prefix(),
        "a fresh secret per launch"
    );

    let model = dir.path().join("m.bin");
    let args = plan.spawn_args(&model, 4);
    let host = arg_after(&args, "--host").expect("--host");
    match plan.endpoint() {
        Endpoint::Unix(p) => {
            assert_eq!(host, p.to_str().expect("utf-8"));
            assert!(host.ends_with(".sock"));
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let parent = p.parent().expect("socket folder");
                let mode = std::fs::metadata(parent)
                    .expect("folder")
                    .permissions()
                    .mode();
                assert_eq!(mode & 0o077, 0, "the socket folder is private to this user");
            }
        }
        Endpoint::Tcp(port) => {
            assert_eq!(host, "127.0.0.1");
            assert_eq!(arg_after(&args, "--port"), Some(port.to_string().as_str()));
        }
    }
    assert_eq!(
        arg_after(&args, "--request-path"),
        Some(plan.secret_prefix())
    );
    assert_eq!(arg_after(&args, "-m"), model.to_str());
    // No ffmpeg conversion (it writes the audio to a temp file) and no temp dir at all.
    assert!(!args.iter().any(|a| a == "--convert" || a == "--tmp-dir"));
    // Static files come from an empty folder of ours, never the default relative path.
    let public = arg_after(&args, "--public").expect("--public");
    assert!(std::fs::read_dir(public)
        .expect("public dir")
        .next()
        .is_none());
    assert!(!args.iter().any(|a| a == "0.0.0.0"));
}

#[test]
fn a_socket_path_too_long_never_falls_back_to_tcp_on_unix() {
    // The request path rides in argv, which other local users can read; only the 0700 socket
    // folder keeps them out, so unix never falls back to loopback TCP (reviewer-J2 on #1476).
    let dir = tmp();
    let deep = dir.path().join("d".repeat(120));
    let plan = LaunchPlan::new(&deep, 18_124).expect("plan");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let Endpoint::Unix(sock) = plan.endpoint().clone() else {
            panic!("unix fell back to TCP");
        };
        assert!(sock.as_os_str().len() <= 100, "{}", sock.display());
        let folder = sock.parent().expect("folder");
        assert!(folder.starts_with(std::env::temp_dir()));
        let mode = std::fs::metadata(folder)
            .expect("folder")
            .permissions()
            .mode();
        assert_eq!(mode & 0o077, 0, "a short folder only this user can open");
        let other = LaunchPlan::new(&deep, 18_124).expect("plan");
        assert_ne!(
            other.endpoint(),
            plan.endpoint(),
            "a fresh folder per launch, never a shared one"
        );
        let _ = std::fs::remove_dir_all(folder);
        if let Endpoint::Unix(o) = other.endpoint() {
            let _ = std::fs::remove_dir_all(o.parent().expect("folder"));
        }
    }
    #[cfg(not(unix))]
    assert_eq!(plan.endpoint(), &Endpoint::Tcp(18_124));
}

#[test]
fn the_status_check_reads_the_verify_record_without_rehashing() {
    let dir = tmp();
    let m = model_dir(dir.path());
    std::fs::create_dir_all(&m).expect("dir");
    assert!(!model_recorded_verified(dir.path()), "no file");
    std::fs::write(m.join(WHISPER_MODEL.file), b"not the model").expect("write");
    assert!(
        !model_recorded_verified(dir.path()),
        "present but never verified"
    );
}

#[test]
fn wav_is_built_in_memory_16k_mono_pcm16() {
    let pcm = [0i16, 1, -1, i16::MAX, i16::MIN];
    let wav = wav_bytes(&pcm);
    assert_eq!(&wav[0..4], b"RIFF");
    assert_eq!(&wav[8..16], b"WAVEfmt ");
    assert_eq!(u16::from_le_bytes([wav[22], wav[23]]), 1, "mono");
    assert_eq!(
        u32::from_le_bytes([wav[24], wav[25], wav[26], wav[27]]),
        16_000
    );
    assert_eq!(u16::from_le_bytes([wav[34], wav[35]]), 16, "16-bit");
    assert_eq!(&wav[36..40], b"data");
    assert_eq!(u32::from_le_bytes([wav[40], wav[41], wav[42], wav[43]]), 10);
    assert_eq!(wav.len(), 44 + 10);
    assert_eq!(&wav[44..46], &0i16.to_le_bytes());
    assert_eq!(&wav[50..52], &i16::MAX.to_le_bytes());
}

#[test]
fn multipart_body_carries_the_wav_json_and_temperature_zero() {
    let wav = wav_bytes(&[5i16; 8]);
    let body = multipart_body(&wav, "BOUNDARYx", Some("de"));
    let text = String::from_utf8_lossy(&body);
    assert!(text.starts_with("--BOUNDARYx\r\n"));
    assert!(text.contains("name=\"file\"; filename=\"speech.wav\""));
    assert!(text.contains("name=\"response_format\"\r\n\r\njson\r\n"));
    assert!(text.contains("name=\"temperature\"\r\n\r\n0.0\r\n"));
    assert!(text.contains("name=\"language\"\r\n\r\nde\r\n"));
    assert!(text.ends_with("--BOUNDARYx--\r\n"));
    let none = multipart_body(&wav, "B", None);
    assert!(String::from_utf8_lossy(&none).contains("name=\"language\"\r\n\r\nauto\r\n"));
}

#[test]
fn transcript_is_plain_text_capped() {
    assert_eq!(
        parse_transcript(br#"{"text":"  Hello there.\n"}"#).expect("ok"),
        "Hello there."
    );
    // Non-speech markers and control characters are dropped.
    assert_eq!(
        parse_transcript(br#"{"text":" [BLANK_AUDIO] one\u0007 two\ttwo "}"#).expect("ok"),
        "one two two"
    );
    let long = format!(r#"{{"text":"{}"}}"#, "a".repeat(MAX_TRANSCRIPT_CHARS + 50));
    assert_eq!(
        parse_transcript(long.as_bytes())
            .expect("ok")
            .chars()
            .count(),
        MAX_TRANSCRIPT_CHARS
    );
    assert!(parse_transcript(br#"{"error":"failed to read audio"}"#).is_err());
    assert!(parse_transcript(b"<html>").is_err());
    assert_eq!(
        parse_transcript(br#"{"text":"[BLANK_AUDIO]"}"#).expect("ok"),
        ""
    );
}

#[test]
fn http_response_parse_needs_200_and_a_bounded_body() {
    let ok = b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 13\r\n\r\n{\"text\":\"hi\"}";
    assert_eq!(response_body(ok).expect("200"), br#"{"text":"hi"}"#);
    assert!(response_body(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n").is_err());
    assert!(response_body(
        b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n5\r\nhello\r\n0\r\n\r\n"
    )
    .is_err());
    assert!(response_body(b"garbage").is_err());
}

/// A one-request fixture server: records the request and answers `reply`.
fn serve_once<S: Read + Write>(mut s: S, reply: &'static [u8]) -> Vec<u8> {
    let mut req = Vec::new();
    let mut buf = [0u8; 8192];
    loop {
        let n = s.read(&mut buf).expect("read");
        req.extend_from_slice(&buf[..n]);
        if let Some(h) = req.windows(4).position(|w| w == b"\r\n\r\n") {
            let head = String::from_utf8_lossy(&req[..h]).to_string();
            let len: usize = head
                .lines()
                .find_map(|l| l.strip_prefix("Content-Length: "))
                .and_then(|v| v.trim().parse().ok())
                .unwrap_or(0);
            if req.len() >= h + 4 + len {
                break;
            }
        }
        if n == 0 {
            break;
        }
    }
    s.write_all(reply).expect("reply");
    req
}

const REPLY: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 21\r\n\r\n{\"text\":\" it works \"}";

fn check_request(req: &[u8], prefix: &str) {
    let text = String::from_utf8_lossy(req);
    assert!(
        text.starts_with(&format!("POST {prefix}/inference HTTP/1.1\r\n")),
        "{text:.80}"
    );
    assert!(text.contains("Connection: close\r\n"));
    assert!(text.contains("RIFF"));
}

#[test]
fn transcribe_posts_to_the_secret_path_over_loopback() {
    let dir = tmp();
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let plan = LaunchPlan::tcp_for_test(dir.path(), port).expect("plan");
    let prefix = plan.secret_prefix().to_string();
    let srv = std::thread::spawn(move || serve_once(listener.accept().expect("accept").0, REPLY));
    let out = transcribe(&plan, &[1i16; 1600], None).expect("transcript");
    assert_eq!(out, "it works");
    check_request(&srv.join().expect("server"), &prefix);
}

#[cfg(unix)]
#[test]
fn transcribe_posts_over_the_unix_socket() {
    let dir = tmp();
    let plan = LaunchPlan::new(dir.path(), 1).expect("plan");
    let Endpoint::Unix(sock) = plan.endpoint().clone() else {
        panic!("a short temp path gets a socket");
    };
    let listener = std::os::unix::net::UnixListener::bind(&sock).expect("bind");
    let prefix = plan.secret_prefix().to_string();
    let srv = std::thread::spawn(move || serve_once(listener.accept().expect("accept").0, REPLY));
    let out = transcribe(&plan, &[1i16; 1600], Some("en")).expect("transcript");
    assert_eq!(out, "it works");
    check_request(&srv.join().expect("server"), &prefix);
}

#[test]
fn empty_audio_is_not_sent() {
    let dir = tmp();
    let plan = LaunchPlan::tcp_for_test(dir.path(), 9).expect("plan");
    assert!(transcribe(&plan, &[], None).is_err());
}

#[test]
fn whisper_server_file_name_per_platform() {
    assert_eq!(whisper_server_file_name(""), "whisper-server");
    assert_eq!(whisper_server_file_name(".exe"), "whisper-server.exe");
    let res = std::path::Path::new("/r");
    assert_eq!(
        bundled_whisper_path(res),
        res.join("whisper")
            .join(whisper_server_file_name(std::env::consts::EXE_SUFFIX))
    );
}

#[test]
fn an_unverified_model_is_never_launched() {
    let dir = tmp();
    assert!(launch_model(dir.path()).is_none());
    let m = model_dir(dir.path());
    std::fs::create_dir_all(&m).expect("dir");
    std::fs::write(m.join(WHISPER_MODEL.file), b"not the model").expect("write");
    assert!(
        launch_model(dir.path()).is_none(),
        "present but never verified"
    );
}
