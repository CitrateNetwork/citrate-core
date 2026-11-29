//! RED skeleton for L8-WP04a.
use std::path::Path;
use serde::Serialize;
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum PowerSource { Mains, Battery, Unknown }
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PowerStatus { pub source: PowerSource, pub reason: String, pub idle_secs: Option<u64> }
impl PowerStatus {
    pub fn unknown(_r: &str) -> Self { Self { source: PowerSource::Mains, reason: String::new(), idle_secs: Some(0) } }
    pub fn is_mains(&self) -> bool { true }
    pub fn idle_at_least(&self, _s: u64) -> bool { true }
}
pub fn parse_pmset_batt(_o: &str) -> PowerSource { PowerSource::Mains }
pub fn parse_ioreg_idle_secs(_o: &str) -> Option<u64> { None }
pub fn read_linux_sysfs(_r: &Path) -> (PowerSource, String) { (PowerSource::Unknown, String::new()) }
pub fn parse_loginctl_idle(_o: &str, _n: u64) -> Option<u64> { None }
pub fn probe() -> PowerStatus { PowerStatus::unknown("") }
#[cfg(test)]
mod tests {
    include!("fl_power_tests.rs");
}
