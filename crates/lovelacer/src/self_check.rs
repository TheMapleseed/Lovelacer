//! Built-in self-checks for the healer (diagnostics before/after self-heal).

use crate::error::{Error, Result};
use crate::fault::Fault;
use crate::fault_history::{
    FAULT_HISTORY_CAPACITY, RecordFaultParams, clear_fault_history, fault_history_len, record_fault,
};
use crate::health::{
    HealthMonitor, HealthMonitorParams, HealthSweepReport, clear_health_monitors,
    register_health_monitor, run_health_monitors,
};
use crate::integrity::{digest_file, fnv1a64};
use crate::mode::{SystemMode, current_mode};
use crate::self_heal::{SELF_CONFIG_UNIT, SELF_IMAGE_UNIT};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

static SELF_MONITORS_INSTALLED: AtomicBool = AtomicBool::new(false);

/// Parameters for [`run_self_checks`].
#[derive(Debug, Clone)]
pub struct SelfCheckConfig {
    /// Known-good image path (required for image check).
    pub known_good_path: PathBuf,
    /// Artifact standing in for the healer image (defaults to current exe).
    pub artifact_path: Option<PathBuf>,
    /// Expected image digest; when `None`, digested from known-good.
    pub expected_digest: Option<u64>,
    /// Optional config path to verify.
    pub config_path: Option<PathBuf>,
    /// Expected config digest.
    pub expected_config_digest: Option<u64>,
    /// When true, require [`SystemMode::Nominal`].
    pub require_nominal_mode: bool,
}

/// One self-check finding.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelfCheckFinding {
    /// Check id (stable string).
    pub id: &'static str,
    /// Whether the check passed.
    pub ok: bool,
    /// Detail message.
    pub detail: String,
}

/// Aggregate self-check report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelfCheckReport {
    /// Individual findings.
    pub findings: Vec<SelfCheckFinding>,
    /// True when every finding is ok.
    pub all_ok: bool,
}

struct FindingParams {
    id: &'static str,
    ok: bool,
    detail: String,
}

impl SelfCheckReport {
    fn push(&mut self, params: FindingParams) {
        if !params.ok {
            self.all_ok = false;
        }
        self.findings.push(SelfCheckFinding {
            id: params.id,
            ok: params.ok,
            detail: params.detail,
        });
    }
}

fn resolve_artifact(cfg: &SelfCheckConfig) -> Result<PathBuf> {
    match &cfg.artifact_path {
        Some(path) => Ok(path.clone()),
        None => std::env::current_exe().map_err(Error::Io),
    }
}

fn expected_image_digest(cfg: &SelfCheckConfig) -> Result<u64> {
    if let Some(d) = cfg.expected_digest {
        return Ok(d);
    }
    digest_file(&cfg.known_good_path)
}

/// Run Lovelacer's internal self-checks (image, optional config, mode, history).
pub fn run_self_checks(cfg: SelfCheckConfig) -> Result<SelfCheckReport> {
    let mut report = SelfCheckReport {
        findings: Vec::with_capacity(8),
        all_ok: true,
    };

    if !cfg.known_good_path.exists() {
        report.push(FindingParams {
            id: "known_good_present",
            ok: false,
            detail: format!("missing {}", cfg.known_good_path.display()),
        });
        return Ok(report);
    }
    report.push(FindingParams {
        id: "known_good_present",
        ok: true,
        detail: cfg.known_good_path.display().to_string(),
    });

    let expected = expected_image_digest(&cfg)?;
    let artifact = resolve_artifact(&cfg)?;
    if !artifact.exists() {
        report.push(FindingParams {
            id: "self_image",
            ok: false,
            detail: format!("artifact missing: {}", artifact.display()),
        });
    } else {
        let actual = digest_file(&artifact)?;
        let ok = actual == expected;
        report.push(FindingParams {
            id: "self_image",
            ok,
            detail: format!(
                "{} expected={expected:#x} actual={actual:#x}",
                artifact.display()
            ),
        });
        if !ok {
            let fault = Fault::reported(format!(
                "self-check image mismatch on {}",
                artifact.display()
            ));
            record_fault(RecordFaultParams {
                unit: SELF_IMAGE_UNIT,
                fault: &fault,
            });
        }
    }

    if let Some(config_path) = &cfg.config_path {
        if !config_path.exists() {
            report.push(FindingParams {
                id: "self_config",
                ok: false,
                detail: format!("config missing: {}", config_path.display()),
            });
        } else {
            let actual = digest_file(config_path)?;
            let expected_cfg = match cfg.expected_config_digest {
                Some(d) => d,
                None => actual,
            };
            let ok = actual == expected_cfg;
            report.push(FindingParams {
                id: "self_config",
                ok,
                detail: format!(
                    "{} expected={expected_cfg:#x} actual={actual:#x}",
                    config_path.display()
                ),
            });
            if !ok {
                let fault = Fault::reported(format!(
                    "self-check config mismatch on {}",
                    config_path.display()
                ));
                record_fault(RecordFaultParams {
                    unit: SELF_CONFIG_UNIT,
                    fault: &fault,
                });
            }
        }
    }

    let mode = current_mode();
    if cfg.require_nominal_mode {
        report.push(FindingParams {
            id: "system_mode",
            ok: mode == SystemMode::Nominal,
            detail: format!("mode={}", mode.as_str()),
        });
    } else {
        report.push(FindingParams {
            id: "system_mode",
            ok: true,
            detail: format!("mode={}", mode.as_str()),
        });
    }

    let hist_len = fault_history_len();
    report.push(FindingParams {
        id: "fault_history_bounded",
        ok: hist_len <= FAULT_HISTORY_CAPACITY,
        detail: format!("len={hist_len} cap={FAULT_HISTORY_CAPACITY}"),
    });

    report.push(FindingParams {
        id: "self_units_named",
        ok: true,
        detail: format!("{SELF_IMAGE_UNIT},{SELF_CONFIG_UNIT}"),
    });

    Ok(report)
}

/// Install built-in health monitors that probe healer self-state.
///
/// Monitors are idempotent (second call is a no-op until
/// [`clear_self_health_monitors`]).
pub fn install_self_health_monitors(cfg: SelfCheckConfig) -> Result<()> {
    if SELF_MONITORS_INSTALLED.swap(true, Ordering::SeqCst) {
        return Ok(());
    }
    // Store sealed check config for monitor callbacks (install once at boot).
    set_monitor_cfg(cfg);
    register_health_monitor(HealthMonitor::new(HealthMonitorParams {
        name: "lovelacer.self_check.image".into(),
        check: monitor_image,
    }))?;
    register_health_monitor(HealthMonitor::new(HealthMonitorParams {
        name: "lovelacer.self_check.mode".into(),
        check: monitor_mode,
    }))?;
    Ok(())
}

/// Clear self health-monitor installation flag and all monitors (tests).
pub fn clear_self_health_monitors() {
    SELF_MONITORS_INSTALLED.store(false, Ordering::SeqCst);
    clear_monitor_cfg();
    clear_health_monitors();
}

/// Run installed self health monitors (and any others registered).
pub fn sweep_self_health() -> HealthSweepReport {
    run_health_monitors()
}

/// Convenience: clear fault history then run self-checks (tests / clean boot).
pub fn reset_and_self_check(cfg: SelfCheckConfig) -> Result<SelfCheckReport> {
    clear_fault_history();
    run_self_checks(cfg)
}

/// Digest helper exported for hosts sealing known-good images.
pub fn seal_bytes(bytes: &[u8]) -> u64 {
    fnv1a64(bytes)
}

/// Whether `path` matches `expected` digest.
pub fn path_matches_digest(path: &Path, expected: u64) -> Result<bool> {
    Ok(digest_file(path)? == expected)
}

use std::sync::{Mutex, OnceLock};

fn monitor_cfg() -> &'static Mutex<Option<SelfCheckConfig>> {
    static CFG: OnceLock<Mutex<Option<SelfCheckConfig>>> = OnceLock::new();
    CFG.get_or_init(|| Mutex::new(None))
}

fn set_monitor_cfg(cfg: SelfCheckConfig) {
    *monitor_cfg()
        .lock()
        .unwrap_or_else(|p| p.into_inner()) = Some(cfg);
}

fn clear_monitor_cfg() {
    *monitor_cfg().lock().unwrap_or_else(|p| p.into_inner()) = None;
}

fn monitor_image() -> std::result::Result<(), String> {
    let cfg = monitor_cfg()
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .clone()
        .ok_or_else(|| "self-check monitor config missing".to_string())?;
    let report = run_self_checks(cfg).map_err(|e| e.to_string())?;
    let image = report
        .findings
        .iter()
        .find(|f| f.id == "self_image")
        .ok_or_else(|| "self_image finding missing".to_string())?;
    if image.ok {
        Ok(())
    } else {
        Err(image.detail.clone())
    }
}

fn monitor_mode() -> std::result::Result<(), String> {
    let mode = current_mode();
    if mode == SystemMode::Safe {
        Err("system mode is Safe".into())
    } else {
        Ok(())
    }
}
