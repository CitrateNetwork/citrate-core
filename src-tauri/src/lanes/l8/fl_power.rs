//! The power source and idle probe behind a member's compute share (L8-WP04a, AR-E11.1).
//!
//! A share that says "mains only" or "idle only" is enforced from what the OS reports, never from
//! a guess. **Unknown is not mains, and unknown idle time is not idle**: the worker waits and the
//! status says why.
//!
//! **Data sources** (Rule 7), read on each call, nothing cached or written:
//!
//! | Platform | Power source | Idle time |
//! |---|---|---|
//! | macOS | `/usr/bin/pmset -g batt`, first line ("Now drawing from 'AC Power'") | `/usr/sbin/ioreg -c IOHIDSystem -d 4`, `HIDIdleTime` (ns) |
//! | Linux | `/sys/class/power_supply/*`: `type`, `online`, `status`, `scope` | `loginctl show-session auto -p IdleHint -p IdleSinceHint` |
//! | Windows | not read yet: `GetSystemPowerStatus` and `GetLastInputInfo` need `windows-sys` features through an L0 Cargo change, so Windows reports unknown (waits) until then |
//!
//! Linux rules, in order: an online `Mains` supply is mains. Otherwise a system battery (scope not
//! `Device`) that is `Charging`, `Full` or `Not charging` is plugged in, so mains; one that is
//! `Discharging` is battery; any other status is unknown. A folder with no system battery and no
//! mains entry is a desktop on mains, and the reason says so. No folder at all is unknown.
//!
//! A UPS (macOS "UPS Power") is not counted as mains: the outage it covers may be about to end.
//!
//! The probe runs two short OS programs by absolute path and reads files; it needs no network,
//! holds no key and changes nothing.

use std::path::Path;

use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum PowerSource {
    Mains,
    Battery,
    Unknown,
}

/// What the OS says right now. Mirrors the `fl_power_status` reply.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PowerStatus {
    pub source: PowerSource,
    /// Why the source is what it is, in plain words (empty only for a plain mains reading).
    pub reason: String,
    /// Seconds since the last keyboard or pointer input, when the OS reports it.
    pub idle_secs: Option<u64>,
}

// The share checks (WP04b) and the worker scheduler (WP06) call these; until then only tests do.
#[cfg_attr(not(test), allow(dead_code))]
impl PowerStatus {
    pub fn unknown(reason: &str) -> Self {
        Self {
            source: PowerSource::Unknown,
            reason: reason.to_string(),
            idle_secs: None,
        }
    }

    /// Only a mains reading counts as mains.
    pub fn is_mains(&self) -> bool {
        self.source == PowerSource::Mains
    }

    /// Idle for at least `secs`. Unknown idle time is never idle.
    pub fn idle_at_least(&self, secs: u64) -> bool {
        self.idle_secs.is_some_and(|i| i >= secs)
    }
}

/// The source named on the first line of `pmset -g batt`.
#[cfg_attr(not(any(test, target_os = "macos")), allow(dead_code))]
pub fn parse_pmset_batt(out: &str) -> PowerSource {
    match out.lines().next().map(str::trim) {
        Some("Now drawing from 'AC Power'") => PowerSource::Mains,
        Some("Now drawing from 'Battery Power'") => PowerSource::Battery,
        _ => PowerSource::Unknown,
    }
}

/// `HIDIdleTime` (nanoseconds, decimal) from `ioreg` output, as whole seconds.
#[cfg_attr(not(any(test, target_os = "macos")), allow(dead_code))]
pub fn parse_ioreg_idle_secs(out: &str) -> Option<u64> {
    let line = out.lines().find(|l| l.contains("\"HIDIdleTime\""))?;
    let v = line.split_once('=')?.1.trim();
    if v.is_empty() || !v.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    v.parse::<u64>().ok().map(|ns| ns / 1_000_000_000)
}

#[cfg_attr(not(any(test, target_os = "linux")), allow(dead_code))]
fn read_trim(p: &Path) -> Option<String> {
    std::fs::read_to_string(p)
        .ok()
        .map(|s| s.trim().to_string())
}

/// The power source from a `power_supply` folder (normally `/sys/class/power_supply`).
#[cfg_attr(not(any(test, target_os = "linux")), allow(dead_code))]
pub fn read_linux_sysfs(root: &Path) -> (PowerSource, String) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return (
            PowerSource::Unknown,
            "this computer does not report its power source".into(),
        );
    };
    let mut battery: Option<String> = None;
    let mut mains_entry = false;
    for e in entries.flatten() {
        let d = e.path();
        match read_trim(&d.join("type")).as_deref() {
            Some("Mains") => {
                mains_entry = true;
                if read_trim(&d.join("online")).as_deref() == Some("1") {
                    return (PowerSource::Mains, String::new());
                }
            }
            Some("Battery") => {
                if read_trim(&d.join("scope")).as_deref() == Some("Device") {
                    continue; // a mouse or headset battery, not this computer's
                }
                let st = read_trim(&d.join("status")).unwrap_or_default();
                // Keep the most cautious reading across batteries: discharging wins.
                if battery.as_deref() != Some("Discharging") {
                    battery = Some(st);
                }
            }
            _ => {}
        }
    }
    match battery.as_deref() {
        Some("Charging" | "Full" | "Not charging") => (PowerSource::Mains, String::new()),
        Some("Discharging") => (PowerSource::Battery, String::new()),
        Some(_) => (
            PowerSource::Unknown,
            "the battery does not say whether it is charging".into(),
        ),
        None if mains_entry => (
            PowerSource::Unknown,
            "the mains supply reports offline and there is no battery".into(),
        ),
        None => (
            PowerSource::Mains,
            "this computer reports no battery, so it runs on mains".into(),
        ),
    }
}

/// Idle seconds from `loginctl show-session -p IdleHint -p IdleSinceHint` at `now_us`
/// (microseconds since the epoch). `IdleHint=no` is 0; a missing or zero hint is unknown.
#[cfg_attr(not(any(test, target_os = "linux")), allow(dead_code))]
pub fn parse_loginctl_idle(out: &str, now_us: u64) -> Option<u64> {
    let get = |k: &str| {
        out.lines()
            .find_map(|l| l.trim().strip_prefix(k)?.strip_prefix('='))
            .map(str::trim)
    };
    match get("IdleHint")? {
        "no" => Some(0),
        "yes" => {
            let since: u64 = get("IdleSinceHint")?.parse().ok()?;
            if since == 0 || since > now_us {
                return None;
            }
            Some((now_us - since) / 1_000_000)
        }
        _ => None,
    }
}

fn run(program: &str, args: &[&str]) -> Option<String> {
    let out = std::process::Command::new(program)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).into_owned())
}

/// Read the power source and idle time from this OS.
pub fn probe() -> PowerStatus {
    #[cfg(target_os = "macos")]
    {
        let source = run("/usr/bin/pmset", &["-g", "batt"])
            .map(|o| parse_pmset_batt(&o))
            .unwrap_or(PowerSource::Unknown);
        let reason = match source {
            PowerSource::Unknown => "macOS did not say whether this Mac is plugged in".into(),
            _ => String::new(),
        };
        let idle_secs = run("/usr/sbin/ioreg", &["-c", "IOHIDSystem", "-d", "4"])
            .and_then(|o| parse_ioreg_idle_secs(&o));
        PowerStatus {
            source,
            reason,
            idle_secs,
        }
    }
    #[cfg(target_os = "linux")]
    {
        let (source, reason) = read_linux_sysfs(Path::new("/sys/class/power_supply"));
        let now_us = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_micros() as u64)
            .unwrap_or(0);
        let args = [
            "show-session",
            "auto",
            "-p",
            "IdleHint",
            "-p",
            "IdleSinceHint",
        ];
        let idle_secs = ["/usr/bin/loginctl", "/bin/loginctl"]
            .iter()
            .find_map(|p| run(p, &args))
            .and_then(|o| parse_loginctl_idle(&o, now_us));
        PowerStatus {
            source,
            reason,
            idle_secs,
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        let _ = run;
        PowerStatus::unknown("this build cannot read the power source on this system yet")
    }
}

/// **fl_power_status**: the power source and idle time the compute share is checked against.
/// Data source: the OS readings in the module header. No network, no writes.
#[tauri::command]
pub async fn fl_power_status() -> Result<PowerStatus, String> {
    tauri::async_runtime::spawn_blocking(probe)
        .await
        .map_err(|_| "the power probe stopped unexpectedly".to_string())
}

#[cfg(test)]
mod tests {
    include!("fl_power_tests.rs");
}
