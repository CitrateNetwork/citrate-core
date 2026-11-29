//! RED skeleton (WP04b).
pub use crate::fl_work::ShareLevel;
use crate::fl_work::{Hours, WorkerTerms};
use crate::lanes::l8::fl_power::PowerStatus;
pub const IDLE_SECS: u64 = 600;
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LocalTime { pub minute_of_day: u16, pub weekday: u8 }
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Wait { Power(String), OutsideHours, Weekend, NotIdle, IdleUnknown, DailyCap }
impl Wait { pub fn words(&self) -> String { String::new() } }
pub fn preset(_l: ShareLevel, floor: &str, data_classes: Vec<String>) -> WorkerTerms {
    WorkerTerms { floor_salt_per_unit: floor.into(), hours: Hours::Any("any".into()), weekdays_only: false, mains_only: false, data_classes, level: None, idle_only: false, max_hours_per_day: None }
}
pub fn in_hours(_h: &Hours, _m: u16) -> bool { false }
pub fn may_run(_t: &WorkerTerms, _p: &PowerStatus, _at: LocalTime, _used: u64) -> Result<(), Wait> { Ok(()) }
pub fn needs_card(_old: &WorkerTerms, _new: &WorkerTerms) -> bool { false }
#[cfg(test)]
mod tests {
    include!("fl_share_tests.rs");
}
