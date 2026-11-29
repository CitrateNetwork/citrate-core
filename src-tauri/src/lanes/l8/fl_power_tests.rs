// L8-WP04a: the power source and idle probe behind a compute share. Written red-first.
//
// The OS outputs below are real shapes: `pmset -g batt` (macOS 15), `ioreg -c IOHIDSystem`
// (the HIDIdleTime property, nanoseconds), `/sys/class/power_supply` (Linux), and
// `loginctl show-session` (systemd). The sysfs trees are built in a temp folder.

use super::*;
use std::path::PathBuf;

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("fl-power-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).expect("tmp");
    d
}

fn supply(root: &std::path::Path, name: &str, files: &[(&str, &str)]) {
    let d = root.join(name);
    std::fs::create_dir_all(&d).expect("supply dir");
    for (f, v) in files {
        std::fs::write(d.join(f), format!("{v}\n")).expect("write");
    }
}

const PMSET_AC: &str = "Now drawing from 'AC Power'\n -InternalBattery-0 (id=4653155)\t100%; charged; 0:00 remaining present: true\n";
const PMSET_BATT: &str = "Now drawing from 'Battery Power'\n -InternalBattery-0 (id=4653155)\t87%; discharging; 5:12 remaining present: true\n";
const PMSET_UPS: &str = "Now drawing from 'UPS Power'\n";

#[test]
fn unknown_power_is_not_mains() {
    let s = PowerStatus::unknown("the power source could not be read");
    assert_eq!(s.source, PowerSource::Unknown);
    assert!(!s.is_mains());
    assert_eq!(s.reason, "the power source could not be read");
    assert!(PowerStatus {
        source: PowerSource::Mains,
        reason: String::new(),
        idle_secs: None
    }
    .is_mains());
    assert!(!PowerStatus {
        source: PowerSource::Battery,
        reason: String::new(),
        idle_secs: None
    }
    .is_mains());
}

#[test]
fn macos_pmset_parsed() {
    assert_eq!(parse_pmset_batt(PMSET_AC), PowerSource::Mains);
    assert_eq!(parse_pmset_batt(PMSET_BATT), PowerSource::Battery);
    // A UPS is mains that may be about to end: not counted as mains.
    assert_eq!(parse_pmset_batt(PMSET_UPS), PowerSource::Unknown);
    assert_eq!(parse_pmset_batt(""), PowerSource::Unknown);
    assert_eq!(
        parse_pmset_batt("Now drawing from 'AC Power"),
        PowerSource::Unknown
    );
    // Only the first line decides; a battery line mentioning AC elsewhere does not.
    assert_eq!(
        parse_pmset_batt("Now drawing from 'Battery Power'\n 'AC Power' note\n"),
        PowerSource::Battery
    );
}

#[test]
fn macos_ioreg_idle_parsed() {
    let out = "    | |   \"HIDIdleTime\" = 12500000000\n    | |   \"HIDParameters\" = {}\n";
    assert_eq!(parse_ioreg_idle_secs(out), Some(12));
    assert_eq!(
        parse_ioreg_idle_secs("\"HIDIdleTime\" = 999999999"),
        Some(0)
    );
    assert_eq!(parse_ioreg_idle_secs("\"HIDIdleTime\" = -5"), None);
    assert_eq!(parse_ioreg_idle_secs("\"HIDIdleTime\" = 0x10"), None);
    assert_eq!(parse_ioreg_idle_secs("no idle here"), None);
}

#[test]
fn linux_sysfs_ac_online_parsed() {
    let r = tmp("ac");
    supply(&r, "AC", &[("type", "Mains"), ("online", "1")]);
    supply(
        &r,
        "BAT0",
        &[("type", "Battery"), ("status", "Discharging")],
    );
    assert_eq!(
        read_linux_sysfs(&r).0,
        PowerSource::Mains,
        "an online mains supply wins"
    );
    supply(&r, "AC", &[("type", "Mains"), ("online", "0")]);
    assert_eq!(read_linux_sysfs(&r).0, PowerSource::Battery);
    std::fs::remove_dir_all(&r).ok();
}

#[test]
fn linux_battery_status_without_a_mains_entry() {
    let r = tmp("bat");
    supply(&r, "BAT0", &[("type", "Battery"), ("status", "Charging")]);
    assert_eq!(
        read_linux_sysfs(&r).0,
        PowerSource::Mains,
        "charging means plugged in"
    );
    supply(
        &r,
        "BAT0",
        &[("type", "Battery"), ("status", "Not charging")],
    );
    assert_eq!(
        read_linux_sysfs(&r).0,
        PowerSource::Mains,
        "held at a charge limit, plugged in"
    );
    supply(&r, "BAT0", &[("type", "Battery"), ("status", "Unknown")]);
    assert_eq!(read_linux_sysfs(&r).0, PowerSource::Unknown);
    std::fs::remove_dir_all(&r).ok();
}

#[test]
fn linux_desktop_with_no_battery_is_mains_and_says_so() {
    let r = tmp("desk");
    let (src, why) = read_linux_sysfs(&r);
    assert_eq!(src, PowerSource::Mains);
    assert!(why.contains("no battery"), "{why}");
    // A peripheral's battery (a mouse) is not this computer's.
    supply(
        &r,
        "hidpp_battery_0",
        &[
            ("type", "Battery"),
            ("scope", "Device"),
            ("status", "Discharging"),
        ],
    );
    assert_eq!(read_linux_sysfs(&r).0, PowerSource::Mains);
    std::fs::remove_dir_all(&r).ok();
}

#[test]
fn linux_missing_sysfs_is_unknown() {
    let (src, why) = read_linux_sysfs(std::path::Path::new("/nonexistent/fl-power"));
    assert_eq!(src, PowerSource::Unknown);
    assert!(!why.is_empty());
}

#[test]
fn linux_loginctl_idle_parsed() {
    let now_us = 1_800_000_000_000_000u64;
    let idle = format!("IdleHint=yes\nIdleSinceHint={}\n", now_us - 600_000_000);
    assert_eq!(parse_loginctl_idle(&idle, now_us), Some(600));
    assert_eq!(
        parse_loginctl_idle("IdleHint=no\nIdleSinceHint=0\n", now_us),
        Some(0)
    );
    assert_eq!(
        parse_loginctl_idle("IdleHint=yes\nIdleSinceHint=0\n", now_us),
        None
    );
    assert_eq!(parse_loginctl_idle("IdleHint=yes\n", now_us), None);
    // A hint from the future (clock change) is not idle time.
    let future = format!("IdleHint=yes\nIdleSinceHint={}\n", now_us + 1);
    assert_eq!(parse_loginctl_idle(&future, now_us), None);
    assert_eq!(parse_loginctl_idle("", now_us), None);
}

#[test]
fn idle_unknown_blocks_idle_only() {
    let s = |idle| PowerStatus {
        source: PowerSource::Mains,
        reason: String::new(),
        idle_secs: idle,
    };
    assert!(
        !s(None).idle_at_least(600),
        "unknown idle time never counts as idle"
    );
    assert!(!s(Some(599)).idle_at_least(600));
    assert!(s(Some(600)).idle_at_least(600));
}

#[test]
fn probe_answers_with_a_reason_when_not_mains() {
    // On any host the probe returns; when it is not mains it says why.
    let s = probe();
    if s.source != PowerSource::Mains {
        assert!(!s.reason.is_empty());
    }
}
