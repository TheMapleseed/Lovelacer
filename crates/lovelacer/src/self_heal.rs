//! Bootstrap self-healing: Lovelacer verifies and restores *itself*.
//!
//! The running process still needs intact code in memory to perform the check.
//! Self-heal therefore:
//!
//! 1. Verifies the **on-disk** image (and optional config) against a digest /
//!    known-good sibling.
//! 2. Restores the on-disk image from the known-good path when corrupted.
//! 3. Optionally **re-execs** so the process loads the healed image.
//!
//! Hosts that need protection against in-memory corruption should also run the
//! process under an outer supervisor (Lovelacer subprocess strategy or OS
//! watchdog) — documented in ``docs/self_heal.rst``.

use crate::config::{EngineConfig, StrategyKind, TerminalPolicy};
use crate::engine::{Engine, RunOutcome};
use crate::error::{Error, Result};
use crate::integrity::{
    IntegrityDigest, IntegrityPolicy, clear_integrity_policy, clear_restore_flag, digest_file,
    last_restore_occurred, set_integrity_policy,
};
use crate::paths::{distinct_file_pair, ensure_under_roots, require_existing_file};
use crate::unit::register_unit;
use std::path::PathBuf;
use std::time::Duration;

/// Internal unit: on-disk process / library image integrity.
pub const SELF_IMAGE_UNIT: &str = "lovelacer.self_image";

/// Internal unit: configuration file integrity.
pub const SELF_CONFIG_UNIT: &str = "lovelacer.self_config";

/// Environment: path to the known-good image used for self-heal.
pub const ENV_KNOWN_GOOD: &str = "LOVELACER_KNOWN_GOOD";

/// Environment: set to `1`/`true` to re-exec after a successful image restore.
pub const ENV_SELF_HEAL_REEXEC: &str = "LOVELACER_SELF_HEAL_REEXEC";

/// Whether the last self-heal restore rewrote the image.
pub fn image_was_restored() -> bool {
    last_restore_occurred()
}

/// Configuration for Lovelacer self-heal bootstrap.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelfHealConfig {
    /// Known-good binary/image path (required).
    pub known_good_path: PathBuf,
    /// Artifact to verify (defaults to current executable).
    pub artifact_path: Option<PathBuf>,
    /// Expected image digest; when `None`, taken from the known-good file.
    pub expected_digest: Option<IntegrityDigest>,
    /// Optional config file to verify the same way.
    pub config_path: Option<PathBuf>,
    /// Expected config digest; when `None` and config_path is set, taken from
    /// a sibling ``.known_good`` file if present, otherwise from the config
    /// file itself at seal time (see [`SelfHealConfig::seal_config_digest`]).
    pub expected_config_digest: Option<IntegrityDigest>,
    /// Re-exec the process after restoring a corrupted image.
    pub reexec_after_image_restore: bool,
    /// Restart budget for self-heal attempts.
    pub restart_budget: u32,
    /// Optional path roots (empty = unrestricted trusted-host selection).
    pub allowed_path_roots: Vec<PathBuf>,
}

impl SelfHealConfig {
    /// Build from environment (`LOVELACER_KNOWN_GOOD`, optional reexec flag).
    pub fn from_env() -> Result<Self> {
        let known = std::env::var(ENV_KNOWN_GOOD).map_err(|_| {
            Error::InvalidArgument(format!(
                "self-heal requires {ENV_KNOWN_GOOD} or an explicit SelfHealConfig"
            ))
        })?;
        if known.is_empty() {
            return Err(Error::InvalidArgument(format!("{ENV_KNOWN_GOOD} is empty")));
        }
        let reexec = match std::env::var(ENV_SELF_HEAL_REEXEC) {
            Ok(v) => matches!(v.to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on"),
            Err(_) => true,
        };
        Ok(Self {
            known_good_path: PathBuf::from(known),
            artifact_path: None,
            expected_digest: None,
            config_path: None,
            expected_config_digest: None,
            reexec_after_image_restore: reexec,
            restart_budget: 3,
            allowed_path_roots: Vec::new(),
        })
    }

    /// Seal expected config digest from the current config file contents.
    pub fn seal_config_digest(mut self) -> Result<Self> {
        let Some(path) = self.config_path.clone() else {
            return Ok(self);
        };
        self.expected_config_digest = Some(digest_file(&path)?);
        Ok(self)
    }
}

/// Report from [`run_self_heal`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelfHealReport {
    /// Outcome for the image unit.
    pub image: RunOutcome,
    /// Outcome for the config unit, if configured.
    pub config: Option<RunOutcome>,
    /// True when the image was restored from known-good.
    pub image_restored: bool,
    /// True when a re-exec was requested (and performed if possible).
    pub reexec_requested: bool,
}

fn self_image_unit() -> std::result::Result<(), String> {
    // Integrity strategy verifies the artifact before this runs.
    Ok(())
}

fn self_config_unit() -> std::result::Result<(), String> {
    // BinaryIntegrity verifies before invoking this unit.
    Ok(())
}

fn integrity_engine(budget: u32) -> Result<Engine> {
    // Build without recursive self-heal bootstrap.
    Engine::from_config(EngineConfig {
        strategy: StrategyKind::BinaryIntegrity,
        restart_budget: budget,
        terminal: TerminalPolicy::ReturnError,
        backoff: Duration::from_millis(10),
        in_process: true,
        restart_window: Duration::ZERO,
        restart_window_max: 0,
        worker_exe: None,
        hang_timeout: Duration::ZERO,
        kill_grace: Duration::from_millis(50),
        allowed_path_roots: Vec::new(),
        self_heal_known_good: None,
        self_heal_artifact: None,
        self_heal_config: None,
        self_heal_reexec: false,
    })
}

fn seal_image_digest(cfg: &SelfHealConfig) -> Result<IntegrityDigest> {
    if let Some(d) = cfg.expected_digest {
        return Ok(d);
    }
    digest_file(&cfg.known_good_path)
}

/// Run Lovelacer self-heal: verify/restore own image (and optional config).
///
/// When `reexec_after_image_restore` is set and a restore occurred, this
/// function replaces the current process via `exec` (Unix) or spawns + exits
/// (non-Unix).
pub fn run_self_heal(cfg: SelfHealConfig) -> Result<SelfHealReport> {
    clear_restore_flag();

    ensure_under_roots(&cfg.known_good_path, &cfg.allowed_path_roots)?;
    let known_good = require_existing_file(&cfg.known_good_path).map_err(|err| match err {
        Error::Io(io) if io.kind() == std::io::ErrorKind::NotFound => {
            Error::InvalidArgument(format!(
                "known-good image missing: {}",
                cfg.known_good_path.display()
            ))
        }
        other => other,
    })?;
    let expected = seal_image_digest(&SelfHealConfig {
        known_good_path: known_good.clone(),
        ..cfg.clone()
    })?;
    // Seal must match the known-good we will restore from (no drift at start).
    let sealed_now = digest_file(&known_good)?;
    if sealed_now != expected {
        return Err(Error::InvalidArgument(format!(
            "known-good digest does not match expected seal: {}",
            known_good.display()
        )));
    }
    let artifact_raw = cfg
        .artifact_path
        .clone()
        .map_or_else(|| std::env::current_exe().map_err(Error::Io), Ok)?;
    ensure_under_roots(&artifact_raw, &cfg.allowed_path_roots)?;
    let (known_good, artifact) = distinct_file_pair(&known_good, &artifact_raw)?;

    set_integrity_policy(IntegrityPolicy {
        artifact_path: Some(artifact),
        known_good_path: Some(known_good.clone()),
        expected_digest: Some(expected),
        allowed_path_roots: cfg.allowed_path_roots.clone(),
    });

    register_unit(SELF_IMAGE_UNIT, self_image_unit);
    let image_engine = integrity_engine(cfg.restart_budget)?;
    let image = image_engine.run_unit(SELF_IMAGE_UNIT)?;
    let image_restored = last_restore_occurred();

    let config_outcome = if let Some(config_path) = cfg.config_path.clone() {
        // Known-good for config: prefer ``path.known_good`` sibling.
        let mut good_cfg = config_path.clone();
        let mut good_name = good_cfg
            .file_name()
            .map(|s| s.to_os_string())
            .unwrap_or_default();
        good_name.push(".known_good");
        good_cfg.set_file_name(good_name);

        let expected_cfg = match cfg.expected_config_digest {
            Some(d) => d,
            None if good_cfg.exists() => digest_file(&good_cfg)?,
            None => {
                return Err(Error::InvalidArgument(format!(
                    "config self-heal requires expected_config_digest or sibling {}",
                    good_cfg.display()
                )));
            }
        };
        let known_good_cfg = if good_cfg.exists() {
            let good = require_existing_file(&good_cfg)?;
            if digest_file(&good)? != expected_cfg {
                return Err(Error::InvalidArgument(format!(
                    "config known-good digest drift: {}",
                    good.display()
                )));
            }
            Some(good)
        } else {
            None
        };

        ensure_under_roots(&config_path, &cfg.allowed_path_roots)?;
        set_integrity_policy(IntegrityPolicy {
            artifact_path: Some(config_path),
            known_good_path: known_good_cfg,
            expected_digest: Some(expected_cfg),
            allowed_path_roots: cfg.allowed_path_roots.clone(),
        });
        register_unit(SELF_CONFIG_UNIT, self_config_unit);
        let cfg_engine = integrity_engine(cfg.restart_budget)?;
        Some(cfg_engine.run_unit(SELF_CONFIG_UNIT)?)
    } else {
        None
    };

    clear_integrity_policy();

    let reexec_requested = image_restored && cfg.reexec_after_image_restore;
    let report = SelfHealReport {
        image,
        config: config_outcome,
        image_restored,
        reexec_requested,
    };

    if reexec_requested {
        reexec_current_process()?;
    }

    Ok(report)
}

fn reexec_current_process() -> Result<()> {
    let exe = std::env::current_exe().map_err(Error::Io)?;
    refresh_executable_signature(&exe)?;
    let args: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();

    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let err = std::process::Command::new(&exe).args(&args).exec();
        Err(Error::Io(err))
    }

    #[cfg(not(unix))]
    {
        let mut child = std::process::Command::new(&exe)
            .args(&args)
            .spawn()
            .map_err(Error::Io)?;
        let status = child.wait().map_err(Error::Io)?;
        let code = status.code().unwrap_or(1);
        // Worker/supervisor exit after handing off to the healed image.
        #[allow(clippy::exit)]
        std::process::exit(code);
    }
}

/// Best-effort signature refresh after on-disk restore (required on macOS).
fn refresh_executable_signature(path: &std::path::Path) -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        let status = std::process::Command::new("/usr/bin/codesign")
            .args(["--force", "--sign", "-"])
            .arg(path)
            .status()
            .map_err(Error::Io)?;
        if !status.success() {
            return Err(Error::Io(std::io::Error::other(format!(
                "codesign --force -s - failed for {}",
                path.display()
            ))));
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = path;
    }
    Ok(())
}
