//! L7-WP17 part b (AR-E9.3, E9.4; F-22, F-23): the Cloudflare WARP client's own answer, read-only.
//!
//! Part a (`net::warp`) tells a WARP address from a tailnet one by its range. This module asks the
//! WARP client itself, as the optional confirmation the lane spec names: is it installed, is its
//! service running, does it need the member (registration or the terms prompt), and is it connected.
//!
//! **Read-only, always.** It runs exactly one command, `warp-cli status` ([`STATUS_ARGS`]), with
//! stdin closed, a deadline ([`STATUS_TIMEOUT`]) and a cap on what it reads. It never passes
//! `--accept-tos`: Cloudflare's setup guides add that flag to every command, but accepting the terms
//! is the member's decision, so a first run that would prompt is reported as [`WarpClient::NeedsSetup`].
//! It never runs `-l` (listen mode streams and does not exit) or a verb that changes WARP (connect,
//! disconnect, registration, mode). When the CLI is not found it says so (Rule 1), never guesses.
//!
//! Data source (Rule 7): `warp-cli status` on this machine. External facts, checked 2026-11-30 on
//! developers.cloudflare.com (Cloudflare One client docs: "Connectivity status", "Deploy the client on
//! headless Linux"): connected prints `Status update: Connected`; a device that is not enrolled
//! reports `Registration Missing`. The install locations below are the clients' default ones and are
//! confirmed on real machines in L7-WP21.
//!
//! Not wired yet: `net_status` (`net/status.rs`) reads only part a. Reporting this answer in
//! `NetStatus.warp` waits on L7-WP08a (core #1164), which edits the same reading; until then nothing
//! calls [`detect`] outside tests.
#![cfg_attr(not(test), allow(dead_code))]

use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use serde::Serialize;

/// The only argv this module ever passes to `warp-cli`.
pub(crate) const STATUS_ARGS: &[&str] = &["status"];
/// Deadline for the status call (the same as the Tailscale CLI's).
pub(crate) const STATUS_TIMEOUT: Duration = Duration::from_secs(4);
/// Largest output read; `warp-cli status` prints two or three lines.
const MAX_STATUS_BYTES: u64 = 64 * 1024;

/// What the WARP client says about itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum WarpClient {
    /// No `warp-cli` found on this machine.
    NotInstalled,
    /// Installed, but its service (`warp-svc`, the CloudflareWARP daemon) does not answer.
    NotRunning,
    /// The member has to finish setup in the WARP app: enroll the device or accept the terms.
    NeedsSetup,
    /// Set up, turned off.
    Disconnected,
    /// Connecting.
    Connecting,
    /// Connected.
    Connected,
    /// The output was not understood, or the run did not finish in time.
    Unknown,
}

/// The value of the `Status update:` line, lowercased, when there is one.
fn status_value(lower: &str) -> Option<&str> {
    lower
        .lines()
        .find_map(|l| l.trim().strip_prefix("status update:"))
        .map(str::trim)
}

/// Parse what `warp-cli status` printed (stdout and stderr together). Never panics.
pub(crate) fn parse_status(text: &str) -> WarpClient {
    let lower = text.to_ascii_lowercase();
    if lower.contains("registration missing")
        || lower.contains("terms of service")
        || lower.contains("--accept-tos")
    {
        return WarpClient::NeedsSetup;
    }
    match status_value(&lower) {
        Some("connected") => return WarpClient::Connected,
        Some("disconnected") => return WarpClient::Disconnected,
        Some("connecting") => return WarpClient::Connecting,
        _ => {}
    }
    if lower.contains("unable to connect") && lower.contains("daemon") {
        return WarpClient::NotRunning;
    }
    WarpClient::Unknown
}

/// Where `warp-cli` may live: each absolute `PATH` entry, then the OS's default install location.
pub(crate) fn candidate_paths(os: &str, path_env: Option<&str>) -> Vec<PathBuf> {
    let exe = if os == "windows" {
        "warp-cli.exe"
    } else {
        "warp-cli"
    };
    let sep = if os == "windows" { ';' } else { ':' };
    let mut v: Vec<PathBuf> = path_env
        .unwrap_or("")
        .split(sep)
        .filter(|d| !d.is_empty())
        .map(|d| Path::new(d).join(exe))
        .filter(|p| p.is_absolute() || (os == "windows" && p.to_string_lossy().contains(":\\")))
        .collect();
    match os {
        "macos" => {
            v.push("/Applications/Cloudflare WARP.app/Contents/Resources/warp-cli".into());
            v.push("/usr/local/bin/warp-cli".into());
        }
        "windows" => v.push("C:\\Program Files\\Cloudflare\\Cloudflare WARP\\warp-cli.exe".into()),
        _ => {
            v.push("/usr/bin/warp-cli".into());
            v.push("/usr/local/bin/warp-cli".into());
        }
    }
    v
}

/// The first candidate that is a file.
pub(crate) fn find_cli(candidates: &[PathBuf]) -> Option<PathBuf> {
    candidates.iter().find(|p| p.is_file()).cloned()
}

/// Run `cli status` once (stdin closed, bounded in time and bytes) and parse it; `None` is
/// [`WarpClient::NotInstalled`]. Blocking.
pub(crate) fn probe(cli: Option<&Path>, timeout: Duration) -> WarpClient {
    let Some(cli) = cli else {
        return WarpClient::NotInstalled;
    };
    let Ok(mut child) = Command::new(cli)
        .args(STATUS_ARGS)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    else {
        return WarpClient::Unknown;
    };
    // Each pipe is read on its own thread, which sends what it read once the pipe closes. The probe
    // waits for that only until the deadline: something the CLI started may keep a pipe open.
    fn drain<R: Read + Send + 'static>(r: Option<R>) -> std::sync::mpsc::Receiver<String> {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let mut buf = Vec::new();
            if let Some(r) = r {
                let _ = r.take(MAX_STATUS_BYTES).read_to_end(&mut buf);
            }
            let _ = tx.send(String::from_utf8_lossy(&buf).into_owned());
        });
        rx
    }
    let out_h = drain(child.stdout.take());
    let err_h = drain(child.stderr.take());
    let started = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if started.elapsed() < timeout => {
                std::thread::sleep(Duration::from_millis(25))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                // Not waited on: a grandchild may still hold the pipes open, and the reader threads
                // end when it does. The answer is Unknown either way.
                return WarpClient::Unknown;
            }
        }
    }
    let left = || timeout.saturating_sub(started.elapsed());
    let (Ok(out), Ok(err)) = (out_h.recv_timeout(left()), err_h.recv_timeout(left())) else {
        return WarpClient::Unknown;
    };
    parse_status(&format!("{out}\n{err}"))
}

/// Ask this machine's WARP client, read-only. Blocking (up to [`STATUS_TIMEOUT`]): call off the
/// main thread. Tests call [`probe`] with a fake CLI instead, so they never start this machine's.
#[cfg_attr(test, allow(dead_code))]
pub(crate) fn detect() -> WarpClient {
    let path_env = std::env::var("PATH").ok();
    let cli = find_cli(&candidate_paths(std::env::consts::OS, path_env.as_deref()));
    probe(cli.as_deref(), STATUS_TIMEOUT)
}

#[cfg(test)]
mod tests {
    include!("warp_cli_tests.rs");
}
