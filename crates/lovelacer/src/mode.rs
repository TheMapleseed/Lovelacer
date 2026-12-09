//! System mode management (Ada featureset D9).

use crate::error::{Error, Result};
use crate::fault::Fault;
use crate::fault_history::{RecordFaultParams, record_fault};
use std::sync::{Mutex, OnceLock};

/// Operational mode for the supervised system.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum SystemMode {
    /// Full capability.
    #[default]
    Nominal,
    /// Reduced capability after recoverable faults.
    Degraded,
    /// Minimum safe configuration after critical faults.
    Safe,
}

impl SystemMode {
    /// Canonical name.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Nominal => "nominal",
            Self::Degraded => "degraded",
            Self::Safe => "safe",
        }
    }

    /// Parse a mode name.
    pub fn parse(name: &str) -> Result<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "nominal" => Ok(Self::Nominal),
            "degraded" => Ok(Self::Degraded),
            "safe" => Ok(Self::Safe),
            other => Err(Error::InvalidArgument(format!(
                "unknown system mode '{other}'"
            ))),
        }
    }

    /// Severity rank (higher = more restrictive).
    pub fn rank(self) -> u8 {
        match self {
            Self::Nominal => 0,
            Self::Degraded => 1,
            Self::Safe => 2,
        }
    }
}

/// Parameters for [`request_mode`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ModeRequest {
    /// Desired mode.
    pub mode: SystemMode,
    /// When true, allow Safe → Nominal / Degraded (explicit recovery).
    pub allow_upgrade: bool,
}

fn mode_cell() -> &'static Mutex<SystemMode> {
    static MODE: OnceLock<Mutex<SystemMode>> = OnceLock::new();
    MODE.get_or_init(|| Mutex::new(SystemMode::Nominal))
}

fn lock_mode() -> std::sync::MutexGuard<'static, SystemMode> {
    mode_cell()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Current system mode.
pub fn current_mode() -> SystemMode {
    *lock_mode()
}

/// Confirmation token required for [`reset_mode`] (`'LMRS'`).
///
/// Not a secret: it is an intentional explicitness gate so Nominal resets are
/// not accidental one-liners. Production recoveries should prefer
/// [`request_mode`] with `allow_upgrade`.
pub const MODE_RESET_CONFIRM: i32 = 0x4c_4d_52_53; // 'LMRS'

/// Reset to Nominal when `confirm == `[`MODE_RESET_CONFIRM`].
///
/// Records an audited fault-history entry. Prefer [`request_mode`] with
/// `allow_upgrade` for production recoveries.
pub fn reset_mode(confirm: i32) -> Result<()> {
    if confirm != MODE_RESET_CONFIRM {
        return Err(Error::InvalidArgument(
            "reset_mode requires MODE_RESET_CONFIRM".into(),
        ));
    }
    let prior = *lock_mode();
    *lock_mode() = SystemMode::Nominal;
    let fault = Fault::reported(format!("mode reset to nominal (was {})", prior.as_str()));
    record_fault(RecordFaultParams {
        unit: "lovelacer.mode",
        fault: &fault,
    });
    Ok(())
}

/// Request a mode transition.
///
/// Downgrades (Nominal → Degraded → Safe) are always allowed.
/// Upgrades require [`ModeRequest::allow_upgrade`].
pub fn request_mode(request: ModeRequest) -> Result<SystemMode> {
    let mut current = lock_mode();
    if request.mode.rank() >= current.rank() {
        *current = request.mode;
        return Ok(*current);
    }
    if request.allow_upgrade {
        *current = request.mode;
        return Ok(*current);
    }
    Err(Error::InvalidArgument(format!(
        "refusing mode upgrade from {} to {} without allow_upgrade",
        current.as_str(),
        request.mode.as_str()
    )))
}
