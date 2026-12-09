//! Periodic health monitors (Ada featureset D7).

use crate::error::{Error, Result};
use crate::fault::{Fault, FaultKind};
use crate::fault_history::{RecordFaultParams, record_fault};
use std::sync::{Mutex, OnceLock};

/// Maximum registered health monitors.
pub const MAX_HEALTH_MONITORS: usize = 32;

/// Health check callback — `Ok(())` means healthy.
pub type HealthCheck = fn() -> std::result::Result<(), String>;

/// Named health monitor registration.
#[derive(Clone)]
pub struct HealthMonitor {
    /// Stable monitor name (also used as fault-history unit).
    pub name: String,
    /// Check body.
    pub check: HealthCheck,
}

/// Parameters for [`register_health_monitor`].
pub struct HealthMonitorParams {
    /// Stable monitor name.
    pub name: String,
    /// Check body.
    pub check: HealthCheck,
}

impl HealthMonitor {
    /// Build a monitor from params.
    pub fn new(params: HealthMonitorParams) -> Self {
        Self {
            name: params.name,
            check: params.check,
        }
    }
}

/// Result of running all monitors once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HealthSweepReport {
    /// Monitors that returned `Ok`.
    pub passed: u32,
    /// Monitors that returned `Err` (also recorded in fault history).
    pub failed: u32,
    /// Names of failed monitors (bounded by [`MAX_HEALTH_MONITORS`]).
    pub failed_names: Vec<String>,
}

#[derive(Default)]
struct MonitorMap {
    items: Vec<HealthMonitor>,
}

fn monitors() -> &'static Mutex<MonitorMap> {
    static MAP: OnceLock<Mutex<MonitorMap>> = OnceLock::new();
    MAP.get_or_init(|| Mutex::new(MonitorMap::default()))
}

fn lock_monitors() -> std::sync::MutexGuard<'static, MonitorMap> {
    monitors()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Register or replace a health monitor by name.
pub fn register_health_monitor(monitor: HealthMonitor) -> Result<()> {
    let mut map = lock_monitors();
    if let Some(existing) = map.items.iter_mut().find(|m| m.name == monitor.name) {
        *existing = monitor;
        return Ok(());
    }
    if map.items.len() >= MAX_HEALTH_MONITORS {
        return Err(Error::InvalidArgument(format!(
            "at most {MAX_HEALTH_MONITORS} health monitors"
        )));
    }
    map.items.push(monitor);
    Ok(())
}

/// Remove all monitors (tests).
pub fn clear_health_monitors() {
    lock_monitors().items.clear();
}

/// Number of registered monitors.
pub fn health_monitor_count() -> usize {
    lock_monitors().items.len()
}

/// Run every registered monitor once.
///
/// Failures are recorded via [`record_fault`] with [`FaultKind::Reported`].
pub fn run_health_monitors() -> HealthSweepReport {
    let items = lock_monitors().items.clone();
    let mut passed = 0u32;
    let mut failed = 0u32;
    let mut failed_names = Vec::new();
    let mut index = 0usize;
    while index < items.len() {
        let Some(monitor) = items.get(index) else {
            break;
        };
        match (monitor.check)() {
            Ok(()) => {
                passed = passed.saturating_add(1);
            }
            Err(message) => {
                failed = failed.saturating_add(1);
                failed_names.push(monitor.name.clone());
                let fault = Fault::new(FaultKind::Reported, message);
                record_fault(RecordFaultParams {
                    unit: monitor.name.as_str(),
                    fault: &fault,
                });
            }
        }
        index = index.saturating_add(1);
    }
    HealthSweepReport {
        passed,
        failed,
        failed_names,
    }
}
