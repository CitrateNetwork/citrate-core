//! A member's compute share: the presets, and whether the worker may run right now (L8-WP04b,
//! AR-E11.1).
//!
//! **Presets** (lane L8 WP04): Light trains 23:00 to 07:00 on mains, any day; Balanced trains
//! only while the machine is idle, at most 6 hours a day, on mains; Full trains any time on
//! mains. A preset is ordinary [`WorkerTerms`] with its `level` set, so the member can still
//! change a value by hand.
//!
//! **The run check** ([`may_run`]) is pure: the scheduler (WP06) passes the terms, the power
//! reading (`lanes::l8::fl_power`), the local time and the machine time already used today, and
//! gets either `Ok` or the reason to wait, in the words Train together shows. Unknown power is
//! never mains and unknown idle time is never idle, so an unreadable machine waits.
//!
//! **Authority** ([`needs_card`]): a change that lets the worker do more (more hours, battery,
//! weekends, not idle-only, a higher or no daily cap, a new data class) needs the member's
//! confirm card; a change that only lowers applies at once, as for the HIC-2 envelope in
//! `fl_work`. The scheduler (WP06) and the share command behind the core card (with L2's HIC-1
//! API) are this module's callers; until they land only the tests call it.

#![cfg_attr(not(test), allow(dead_code))]

pub use crate::fl_work::ShareLevel;
use crate::fl_work::{Hours, WorkerTerms};
use crate::lanes::l8::fl_power::PowerStatus;

/// How long the machine must have had no input to count as idle.
pub const IDLE_SECS: u64 = 600;
/// Balanced's daily cap.
pub const BALANCED_HOURS_PER_DAY: u32 = 6;

/// The member's local wall clock: minutes since local midnight and the weekday (0 = Sunday).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalTime {
    pub minute_of_day: u16,
    pub weekday: u8,
}

/// Why the worker waits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Wait {
    /// Not on mains, with the power probe's reason.
    Power(String),
    OutsideHours,
    Weekend,
    NotIdle,
    IdleUnknown,
    DailyCap,
}

impl Wait {
    /// The words the status shows.
    pub fn words(&self) -> String {
        match self {
            Wait::Power(why) if why.is_empty() => "Waiting for power".into(),
            Wait::Power(why) => format!("Waiting for power: {why}"),
            Wait::OutsideHours => "Waiting for your training hours".into(),
            Wait::Weekend => "Waiting for a weekday".into(),
            Wait::NotIdle => "Waiting for this computer to be idle".into(),
            Wait::IdleUnknown => "Waiting: this computer does not report whether it is idle".into(),
            Wait::DailyCap => "Done for today: your daily hours are used".into(),
        }
    }
}

/// The terms for preset `level`, keeping the member's floor (none when not set) and data classes.
pub fn preset(level: ShareLevel, floor: Option<&str>, data_classes: Vec<String>) -> WorkerTerms {
    let any = || Hours::Any("any".into());
    let (hours, idle_only, max_hours_per_day) = match level {
        ShareLevel::Light => (
            Hours::Window {
                start: "23:00".into(),
                end: "07:00".into(),
            },
            false,
            None,
        ),
        ShareLevel::Balanced => (any(), true, Some(BALANCED_HOURS_PER_DAY)),
        ShareLevel::Full => (any(), false, None),
    };
    WorkerTerms {
        floor_salt_per_unit: floor.map(Into::into),
        hours,
        weekdays_only: false,
        mains_only: true,
        data_classes,
        level: Some(level),
        idle_only,
        max_hours_per_day,
    }
}

/// Minutes since midnight of `"HH:MM"` (already validated by `WorkerTerms::problem`).
fn minutes(hhmm: &str) -> Option<u16> {
    let (h, m) = hhmm.split_once(':')?;
    Some(h.parse::<u16>().ok()? * 60 + m.parse::<u16>().ok()?)
}

/// Is `minute_of_day` inside `hours`? A window runs from `start` up to (not including) `end`
/// and may cross midnight; a window whose start equals its end never runs.
pub fn in_hours(hours: &Hours, minute_of_day: u16) -> bool {
    match hours {
        Hours::Any(a) => a == "any",
        Hours::Window { start, end } => match (minutes(start), minutes(end)) {
            (Some(s), Some(e)) if s < e => (s..e).contains(&minute_of_day),
            (Some(s), Some(e)) if s > e => minute_of_day >= s || minute_of_day < e,
            _ => false,
        },
    }
}

/// May the worker run now? The first reason to wait, in this order: power, weekday, hours,
/// daily cap, idle.
pub fn may_run(
    terms: &WorkerTerms,
    power: &PowerStatus,
    now: LocalTime,
    used_today_secs: u64,
) -> Result<(), Wait> {
    if terms.mains_only && !power.is_mains() {
        return Err(Wait::Power(power.reason.clone()));
    }
    if terms.weekdays_only && (now.weekday == 0 || now.weekday == 6) {
        return Err(Wait::Weekend);
    }
    if !in_hours(&terms.hours, now.minute_of_day) {
        return Err(Wait::OutsideHours);
    }
    if let Some(h) = terms.max_hours_per_day {
        if used_today_secs >= u64::from(h) * 3600 {
            return Err(Wait::DailyCap);
        }
    }
    if terms.idle_only {
        match power.idle_secs {
            None => return Err(Wait::IdleUnknown),
            Some(i) if i < IDLE_SECS => return Err(Wait::NotIdle),
            Some(_) => {}
        }
    }
    Ok(())
}

/// Does `new` allow any minute of the day that `old` did not?
fn hours_widen(old: &Hours, new: &Hours) -> bool {
    (0..24 * 60).any(|m| in_hours(new, m) && !in_hours(old, m))
}

/// Does going from `old` to `new` let the worker do more than `old` allowed?
pub fn needs_card(old: &WorkerTerms, new: &WorkerTerms) -> bool {
    let cap = |t: &WorkerTerms| t.max_hours_per_day.unwrap_or(u32::MAX);
    hours_widen(&old.hours, &new.hours)
        || (old.mains_only && !new.mains_only)
        || (old.weekdays_only && !new.weekdays_only)
        || (old.idle_only && !new.idle_only)
        || cap(new) > cap(old)
        || new
            .data_classes
            .iter()
            .any(|c| !old.data_classes.contains(c))
}

#[cfg(test)]
mod tests {
    include!("fl_share_tests.rs");
}
