// L7-WP17 part b: the read-only `warp-cli status` probe. Written red-first.

use super::*;

#[test]
fn warp_cli_argv_is_status_only() {
    // The only argv ever passed. Never `--accept-tos` (accepting Cloudflare's terms is the
    // member's decision), never `-l`/`--listen` (streams and does not exit), never a verb that
    // changes WARP (connect, disconnect, registration, mode, tunnel, debug).
    assert_eq!(STATUS_ARGS, &["status"]);
    for a in STATUS_ARGS {
        assert!(!a.starts_with('-'), "{a}");
    }
}

#[test]
fn connected_disconnected_and_connecting_are_read_from_the_status_line() {
    assert_eq!(parse_status("Status update: Connected\nNetwork: healthy\n"), WarpClient::Connected);
    assert_eq!(parse_status("Status update: Connected\nSuccess\n"), WarpClient::Connected);
    // "Disconnected" contains "connected": the value is matched whole.
    assert_eq!(
        parse_status("Status update: Disconnected\nReason: Manual Disconnection\n"),
        WarpClient::Disconnected
    );
    assert_eq!(parse_status("Status update: Connecting\n"), WarpClient::Connecting);
    assert_eq!(parse_status("status update: CONNECTED\r\n"), WarpClient::Connected);
}

#[test]
fn a_missing_registration_or_terms_prompt_needs_the_member() {
    assert_eq!(
        parse_status("Status update: Registration Missing\nReason: Manual Deletion\n"),
        WarpClient::NeedsSetup
    );
    assert_eq!(
        parse_status("Error: Registration Missing due to: Does not exist in API\n"),
        WarpClient::NeedsSetup
    );
    assert_eq!(
        parse_status("NOTICE:\n\nCloudflare only collects limited DNS query and traffic data ... \
            Accept Terms of Service and Privacy Policy? [y/N]"),
        WarpClient::NeedsSetup
    );
}

#[test]
fn a_daemon_that_does_not_answer_is_not_running() {
    assert_eq!(
        parse_status("Unable to connect to the CloudflareWARP daemon. Maybe the daemon is not running?\n"),
        WarpClient::NotRunning
    );
}

#[test]
fn anything_else_is_unknown_not_guessed() {
    for text in ["", "   ", "{}", "Status update:", "Status update: Building a Tunnel", "warp-cli 2026.10.1"] {
        assert_eq!(parse_status(text), WarpClient::Unknown, "{text:?}");
    }
}

#[test]
fn the_cli_is_looked_for_on_path_then_where_each_os_installs_it() {
    let mac = candidate_paths("macos", Some("/opt/x:/usr/bin"));
    assert_eq!(mac[0], PathBuf::from("/opt/x/warp-cli"));
    assert_eq!(mac[1], PathBuf::from("/usr/bin/warp-cli"));
    assert!(mac.contains(&PathBuf::from("/Applications/Cloudflare WARP.app/Contents/Resources/warp-cli")));
    let win = candidate_paths("windows", Some("C:\\a;C:\\b"));
    assert_eq!(win[0], Path::new("C:\\a").join("warp-cli.exe"));
    assert!(win.contains(&PathBuf::from("C:\\Program Files\\Cloudflare\\Cloudflare WARP\\warp-cli.exe")));
    let linux = candidate_paths("linux", None);
    assert!(linux.contains(&PathBuf::from("/usr/bin/warp-cli")));
    // Empty PATH entries are skipped (a relative "warp-cli" in the working directory is never run).
    assert!(candidate_paths("linux", Some("::")).iter().all(|p| p.is_absolute()));
}

#[test]
fn no_cli_found_is_reported_as_not_installed() {
    assert_eq!(probe(None, STATUS_TIMEOUT), WarpClient::NotInstalled);
    let missing = std::env::temp_dir().join("citrate-wp17b-no-such-dir").join("warp-cli");
    assert_eq!(find_cli(&[missing]), None);
}

#[cfg(unix)]
fn fake_cli(name: &str, body: &str) -> PathBuf {
    use std::os::unix::fs::PermissionsExt;
    let dir = std::env::temp_dir().join(format!("citrate-wp17b-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("dir");
    let p = dir.join("warp-cli");
    std::fs::write(&p, format!("#!/bin/sh\n{body}\n")).expect("write");
    std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).expect("chmod");
    p
}

#[cfg(unix)]
#[test]
fn the_probe_runs_the_cli_with_status_only_and_reads_its_answer() {
    // The fake prints its argv: anything but exactly "status" fails the parse.
    let p = fake_cli(
        "argv",
        r#"[ "$#" = 1 ] && [ "$1" = status ] && echo "Status update: Connected" || echo "bad argv: $*""#,
    );
    assert_eq!(probe(Some(&p), STATUS_TIMEOUT), WarpClient::Connected);
    // Exit status does not matter; the text does (warp-cli exits non-zero when it cannot reach the daemon).
    let p = fake_cli("daemon", "echo 'Unable to connect to the CloudflareWARP daemon.' >&2; exit 1");
    assert_eq!(probe(Some(&p), STATUS_TIMEOUT), WarpClient::NotRunning);
}

#[cfg(unix)]
#[test]
fn a_cli_that_hangs_is_killed_at_the_deadline() {
    // A terms prompt waiting on stdin, or a stuck daemon: stdin is closed and the run is bounded.
    let p = fake_cli("hang", "sleep 30");
    let started = std::time::Instant::now();
    assert_eq!(probe(Some(&p), Duration::from_millis(300)), WarpClient::Unknown);
    assert!(started.elapsed() < Duration::from_secs(5), "{:?}", started.elapsed());
}

#[cfg(unix)]
#[test]
fn a_child_left_holding_the_pipes_does_not_hold_the_probe() {
    // Review note on #1230: the CLI exits, but something it started keeps stdout open. The probe
    // still answers within the deadline, from what it read before the deadline.
    let p = fake_cli("grandchild", "sleep 30 &\necho 'Status update: Connected'");
    let started = std::time::Instant::now();
    assert_eq!(probe(Some(&p), Duration::from_millis(500)), WarpClient::Unknown);
    assert!(started.elapsed() < Duration::from_secs(5), "{:?}", started.elapsed());
}
