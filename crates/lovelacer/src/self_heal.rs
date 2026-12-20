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
    IntegrityDigest, IntegrityPolicy, artifact_is_current_exe, cache_running_image_digest,
    clear_restore_flag, digest_file, get_integrity_policy, reseal_running_image_digest,
    running_image_digest, set_integrity_policy,
};
use crate::paths::{
    create_exclusive_regular, current_exe_path, default_self_heal_path_roots, distinct_file_pair,
    ensure_under_roots, open_existing_regular, reject_symlink, require_confining_root,
    require_confining_roots, require_existing_file,
};
use crate::unit::register_unit;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Set when a restore requires re-exec that has not replaced this process.
static REEXEC_PENDING: AtomicBool = AtomicBool::new(false);
/// True only when the process image, not a config sibling, was restored.
static IMAGE_RESTORED: AtomicBool = AtomicBool::new(false);
/// Serializes self-heal so concurrent restores cannot swap global policy.
static SELF_HEAL_LOCK: Mutex<()> = Mutex::new(());
/// Image pair and digest that the pending re-exec is allowed to load.
static REEXEC_STATE: Mutex<Option<PendingReexec>> = Mutex::new(None);

struct PendingReexec {
    digest: IntegrityDigest,
    known_good: PathBuf,
    artifact: PathBuf,
}

struct RememberReexecParams<'a> {
    digest: IntegrityDigest,
    known_good: &'a Path,
    artifact: &'a Path,
}

/// Internal unit: on-disk process / library image integrity.
pub const SELF_IMAGE_UNIT: &str = "lovelacer.self_image";

/// Internal unit: configuration file integrity.
pub const SELF_CONFIG_UNIT: &str = "lovelacer.self_config";

/// Environment: path to the known-good image used for self-heal.
pub const ENV_KNOWN_GOOD: &str = "LOVELACER_KNOWN_GOOD";

/// Environment: set to `1`/`true` to re-exec after a successful image restore.
pub const ENV_SELF_HEAL_REEXEC: &str = "LOVELACER_SELF_HEAL_REEXEC";

/// Environment: absolute confining path root for env-driven self-heal (repeat via `:` / `;`).
///
/// Trusted-host channel (same trust class as [`ENV_KNOWN_GOOD`]). Filesystem
/// roots such as `/` are rejected; use [`ENV_ALLOW_UNRESTRICTED_PATHS`] for
/// unrestricted mode.
pub const ENV_ALLOWED_PATH_ROOT: &str = "LOVELACER_ALLOWED_PATH_ROOT";

/// Environment: set to `1`/`true` to keep unrestricted roots for env-driven self-heal.
///
/// Trusted-host opt-in only — an attacker who can set process environment can
/// already redirect [`ENV_KNOWN_GOOD`]. Prefer [`ENV_ALLOWED_PATH_ROOT`] or the
/// exe-parent default when the environment may be influenced.
pub const ENV_ALLOW_UNRESTRICTED_PATHS: &str = "LOVELACER_ALLOW_UNRESTRICTED_PATHS";

/// Whether the last self-heal restore rewrote the image.
pub fn image_was_restored() -> bool {
    IMAGE_RESTORED.load(Ordering::SeqCst)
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
    ///
    /// Path roots default to the current executable's parent directory so an
    /// attacker-controlled `LOVELACER_KNOWN_GOOD` cannot restore+reexec from
    /// an arbitrary location. Set [`ENV_ALLOWED_PATH_ROOT`] for additional /
    /// alternate absolute roots, or [`ENV_ALLOW_UNRESTRICTED_PATHS`] for the
    /// trusted-host unrestricted mode (same as an explicit empty-root config).
    ///
    /// Re-exec defaults to enabled under confined roots when the known-good is
    /// a sibling of the current executable. Under unrestricted env mode, or
    /// when the known-good is not an exe sibling, re-exec requires an explicit
    /// [`ENV_SELF_HEAL_REEXEC`] opt-in.
    pub fn from_env() -> Result<Self> {
        cache_running_image_digest();
        let known = std::env::var(ENV_KNOWN_GOOD).map_err(|_| {
            Error::InvalidArgument(format!(
                "self-heal requires {ENV_KNOWN_GOOD} or an explicit SelfHealConfig"
            ))
        })?;
        if known.is_empty() {
            return Err(Error::InvalidArgument(format!("{ENV_KNOWN_GOOD} is empty")));
        }
        let known_good_path = PathBuf::from(known);
        let allowed_path_roots = roots_from_env()?;
        let unrestricted = allowed_path_roots.is_empty();
        let sibling = known_good_is_exe_sibling(&known_good_path);
        let reexec = match std::env::var(ENV_SELF_HEAL_REEXEC) {
            Ok(v) => matches!(v.to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on"),
            // Confined + exe-sibling: reexec on. Otherwise require explicit env.
            Err(_) => !unrestricted && sibling,
        };
        Ok(Self {
            known_good_path,
            artifact_path: None,
            expected_digest: None,
            config_path: None,
            expected_config_digest: None,
            reexec_after_image_restore: reexec,
            restart_budget: 3,
            allowed_path_roots,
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
        allow_unrestricted_paths: true,
        self_heal_known_good: None,
        self_heal_artifact: None,
        self_heal_config: None,
        self_heal_reexec: false,
    })
}

fn seal_image_digest(cfg: &SelfHealConfig, artifact: &Path) -> Result<IntegrityDigest> {
    if let Some(d) = cfg.expected_digest {
        return Ok(d);
    }
    let known = digest_file(&cfg.known_good_path)?;
    let current = artifact_is_current_exe(artifact);
    if cfg.reexec_after_image_restore && !current {
        return Err(Error::InvalidArgument(
            "unpinned re-exec requires the artifact to be the current executable".into(),
        ));
    }
    if current {
        // Unpinned bootstrap must not treat an attacker-chosen known-good as
        // authority over the image this process is already running.
        let running = running_image_digest()?;
        if known != running {
            return Err(Error::InvalidArgument(format!(
                "known-good digest does not match the running image: {}",
                cfg.known_good_path.display()
            )));
        }
        return Ok(running);
    }
    Ok(known)
}

/// Run Lovelacer self-heal: verify/restore own image (and optional config).
///
/// When `reexec_after_image_restore` is set and a restore occurred, this
/// function replaces the current process via `exec` (Unix) or spawns + exits
/// (non-Unix).
pub fn run_self_heal(cfg: SelfHealConfig) -> Result<SelfHealReport> {
    let _heal_guard = SELF_HEAL_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    cache_running_image_digest();
    clear_restore_flag();
    IMAGE_RESTORED.store(false, Ordering::SeqCst);
    let _policy_guard = IntegrityPolicyRestore {
        previous: get_integrity_policy(),
    };
    require_confining_roots(&cfg.allowed_path_roots)?;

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
    let artifact_raw = cfg
        .artifact_path
        .clone()
        .map_or_else(current_exe_path, Ok)?;
    ensure_under_roots(&artifact_raw, &cfg.allowed_path_roots)?;
    let (known_good, artifact) = distinct_file_pair(&known_good, &artifact_raw)?;
    let sealed_now = digest_file(&known_good)?;
    let expected = match pending_reexec_for_pair(&known_good, &artifact) {
        // A prior restore of this same pair already authenticated the image;
        // macOS resign may have changed the bytes, so a caller pin from
        // before that resign must not block the pending re-exec retry.
        Some(pending) if sealed_now == pending => pending,
        Some(_) => {
            return Err(Error::Internal(
                "pending re-exec known-good digest changed; refusing to reseal".into(),
            ));
        }
        None => {
            let pinned = seal_image_digest(
                &SelfHealConfig {
                    known_good_path: known_good.clone(),
                    ..cfg.clone()
                },
                &artifact,
            )?;
            // Seal must match the known-good we will restore from (no drift at start).
            if sealed_now != pinned {
                return Err(Error::InvalidArgument(format!(
                    "known-good digest does not match expected seal: {}",
                    known_good.display()
                )));
            }
            pinned
        }
    };

    set_integrity_policy(IntegrityPolicy {
        artifact_path: Some(artifact.clone()),
        known_good_path: Some(known_good.clone()),
        expected_digest: Some(expected),
        allowed_path_roots: cfg.allowed_path_roots.clone(),
    });

    register_unit(SELF_IMAGE_UNIT, self_image_unit);
    let artifact_before = digest_file(&artifact).ok();
    let image_engine = integrity_engine(cfg.restart_budget)?;
    let image = image_engine.run_unit(SELF_IMAGE_UNIT)?;
    let artifact_after = digest_file(&artifact)?;
    let image_restored = artifact_before != Some(artifact_after) && artifact_after == expected;
    IMAGE_RESTORED.store(image_restored, Ordering::SeqCst);
    if image_restored && cfg.reexec_after_image_restore {
        // Record the retry before config heal or resign prepare can fail.
        // Otherwise the next call sees a matching on-disk image and skips
        // re-exec while the old in-memory image is still running.
        remember_reexec_pending(RememberReexecParams {
            digest: expected,
            known_good: &known_good,
            artifact: &artifact,
        });
    }

    let config_outcome = if let Some(config_path) = cfg.config_path.clone() {
        // Known-good for config: prefer ``path.known_good`` sibling.
        let mut good_cfg = config_path.clone();
        let mut good_name = good_cfg
            .file_name()
            .map(|s| s.to_os_string())
            .unwrap_or_default();
        good_name.push(".known_good");
        good_cfg.set_file_name(good_name);

        // Confine both paths before any digest/open so an untrusted config
        // path cannot hash a sibling outside allowed_path_roots.
        ensure_under_roots(&config_path, &cfg.allowed_path_roots)?;
        ensure_under_roots(&good_cfg, &cfg.allowed_path_roots)?;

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

    let pending_here = pending_reexec_for_pair(&known_good, &artifact).is_some();
    let reexec_requested = (image_restored || pending_here) && cfg.reexec_after_image_restore;
    let report = SelfHealReport {
        image,
        config: config_outcome,
        image_restored,
        reexec_requested,
    };

    if reexec_requested {
        // Refresh local signature (macOS) then keep known-good in lockstep if
        // that refresh changed image bytes — otherwise the next bootstrap
        // digest check would restore + re-exec forever.
        let published = prepare_restored_image_for_reexec(PrepareReexecParams {
            artifact: &artifact,
            known_good: &known_good,
            expected,
        })?;
        remember_reexec_pending(RememberReexecParams {
            digest: published,
            known_good: &known_good,
            artifact: &artifact,
        });
        reexec_current_process(&artifact)?;
        clear_reexec_pending();
    }

    Ok(report)
}

fn remember_reexec_pending(params: RememberReexecParams<'_>) {
    let mut slot = REEXEC_STATE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    *slot = Some(PendingReexec {
        digest: params.digest,
        known_good: params.known_good.to_path_buf(),
        artifact: params.artifact.to_path_buf(),
    });
    REEXEC_PENDING.store(true, Ordering::SeqCst);
}

fn pending_reexec_for_pair(known_good: &Path, artifact: &Path) -> Option<IntegrityDigest> {
    if !REEXEC_PENDING.load(Ordering::SeqCst) {
        return None;
    }
    let slot = REEXEC_STATE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    let pending = slot.as_ref()?;
    if pending.known_good == known_good && pending.artifact == artifact {
        Some(pending.digest)
    } else {
        None
    }
}

fn clear_reexec_pending() {
    REEXEC_PENDING.store(false, Ordering::SeqCst);
    let mut slot = REEXEC_STATE
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    *slot = None;
}

/// True when `known_good` shares a confining parent directory with the current exe.
///
/// Classification failure only disables the default re-exec choice; it does not
/// abort env bootstrap.
fn known_good_is_exe_sibling(known_good: &Path) -> bool {
    let Ok(Some(known_parent)) = crate::paths::confining_parent_of(known_good) else {
        return false;
    };
    let Ok(exe) = current_exe_path() else {
        return false;
    };
    let Ok(Some(exe_parent)) = crate::paths::confining_parent_of(&exe) else {
        return false;
    };
    known_parent == exe_parent
}

fn roots_from_env() -> Result<Vec<PathBuf>> {
    let mut roots = Vec::new();
    if let Ok(raw) = std::env::var(ENV_ALLOWED_PATH_ROOT) {
        let sep = if cfg!(windows) { ';' } else { ':' };
        for part in raw.split(sep) {
            if part.is_empty() {
                continue;
            }
            let root = PathBuf::from(part);
            // Confining check blocks `/` / drive-root widen-to-unrestricted.
            require_confining_root(&root)?;
            roots.push(root);
        }
    }
    if !roots.is_empty() {
        return Ok(roots);
    }
    let unrestricted = match std::env::var(ENV_ALLOW_UNRESTRICTED_PATHS) {
        Ok(v) => matches!(v.to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on"),
        Err(_) => false,
    };
    if unrestricted {
        // Trusted-host opt-in (documented); default remains exe-parent confine.
        return Ok(Vec::new());
    }
    default_self_heal_path_roots()
}

/// After restore: authenticate both images against the sealed digest, re-sign a
/// private snapshot, then publish those bytes to the artifact and known-good.
///
/// The live artifact is never treated as authoritative. A post-restore rewrite
/// that no longer matches `expected` fails closed instead of resealing
/// known-good from untrusted bytes. macOS ad-hoc `codesign` is not
/// deterministic across files, so lockstep publishes the same signed snapshot
/// to both paths. Callers that pin `expected_digest` must reseal after that
/// local resign; Engine/FFI/env bootstrap leave the pin unset and reseal from
/// the updated known-good.
struct PrepareReexecParams<'a> {
    artifact: &'a Path,
    known_good: &'a Path,
    expected: IntegrityDigest,
}

fn prepare_restored_image_for_reexec(params: PrepareReexecParams<'_>) -> Result<IntegrityDigest> {
    let PrepareReexecParams {
        artifact,
        known_good,
        expected,
    } = params;
    reject_symlink(artifact)?;
    reject_symlink(known_good)?;
    if digest_file(artifact)? != expected || digest_file(known_good)? != expected {
        return Err(Error::Internal(format!(
            "refusing re-exec prepare: restored image is not the sealed digest ({})",
            artifact.display()
        )));
    }

    let stage = resign_sidecar(artifact, "stage")?;
    if let Err(err) = copy_regular_file(artifact, &stage) {
        let _ = std::fs::remove_file(&stage);
        return Err(err);
    }
    if digest_file(&stage)? != expected {
        let _ = std::fs::remove_file(&stage);
        return Err(Error::Internal(format!(
            "re-exec stage digest mismatch: {}",
            artifact.display()
        )));
    }
    if let Err(err) = refresh_executable_signature_if_required(&stage) {
        let _ = std::fs::remove_file(&stage);
        return Err(err);
    }
    let signed = digest_file(&stage)?;
    if signed == expected {
        let _ = std::fs::remove_file(&stage);
        if digest_file(artifact)? != expected || digest_file(known_good)? != expected {
            return Err(Error::Internal(
                "restored image drifted before re-exec".into(),
            ));
        }
        return Ok(expected);
    }

    // Local resign changed the snapshot. known-good must still be the sealed
    // image before that snapshot is published onto it.
    if digest_file(known_good)? != expected {
        let _ = std::fs::remove_file(&stage);
        return Err(Error::Internal(format!(
            "known-good digest drift before resign publish: {}",
            known_good.display()
        )));
    }
    let backup = resign_sidecar(known_good, "bak")?;
    if let Err(err) = copy_regular_file(known_good, &backup) {
        let _ = std::fs::remove_file(&stage);
        let _ = std::fs::remove_file(&backup);
        return Err(err);
    }
    if digest_file(&backup)? != expected {
        let _ = std::fs::remove_file(&stage);
        let _ = std::fs::remove_file(&backup);
        return Err(Error::Internal(format!(
            "known-good backup digest mismatch: {}",
            known_good.display()
        )));
    }
    // Publish the runnable artifact first so a later known-good failure can
    // roll the sealed recovery image back from `backup`.
    if let Err(err) = publish_signed_image(PublishSignedParams {
        stage: &stage,
        dest: artifact,
        signed,
    }) {
        let _ = std::fs::remove_file(&stage);
        let _ = std::fs::remove_file(&backup);
        return Err(err);
    }
    if let Err(err) = publish_signed_image(PublishSignedParams {
        stage: &stage,
        dest: known_good,
        signed,
    }) {
        let _ = replace_published_file(&backup, known_good);
        let _ = restore_artifact_from_known_good(known_good, artifact);
        let _ = std::fs::remove_file(&stage);
        return Err(err);
    }
    let _ = std::fs::remove_file(&stage);
    if digest_file(artifact)? != signed || digest_file(known_good)? != signed {
        if replace_published_file(&backup, known_good).is_err() {
            return Err(Error::Internal(format!(
                "signed image publish digest mismatch; sealed backup retained at {}",
                backup.display()
            )));
        }
        let _ = restore_artifact_from_known_good(known_good, artifact);
        return Err(Error::Internal(
            "signed image publish digest mismatch".into(),
        ));
    }
    let _ = std::fs::remove_file(&backup);
    reseal_running_image_digest(signed);
    Ok(signed)
}

fn restore_artifact_from_known_good(known_good: &Path, artifact: &Path) -> Result<()> {
    let tmp = resign_sidecar(artifact, "rollback")?;
    if let Err(err) = copy_regular_file(known_good, &tmp) {
        let _ = std::fs::remove_file(&tmp);
        return Err(err);
    }
    if let Err(err) = replace_published_file(&tmp, artifact) {
        let _ = std::fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(())
}

fn copy_regular_file(from: &Path, to: &Path) -> Result<()> {
    let mut out = create_exclusive_regular(to)?;
    let mut input = open_existing_regular(from)?;
    let mut buf = [0u8; 8192];
    loop {
        let n = std::io::Read::read(&mut input, &mut buf).map_err(Error::Io)?;
        if n == 0 {
            break;
        }
        std::io::Write::write_all(&mut out, &buf[..n]).map_err(Error::Io)?;
    }
    std::io::Write::flush(&mut out).map_err(Error::Io)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(from)
            .map(|m| m.permissions().mode())
            .unwrap_or(0o755);
        let _ = std::fs::set_permissions(to, std::fs::Permissions::from_mode(mode));
    }
    Ok(())
}

struct PublishSignedParams<'a> {
    stage: &'a Path,
    dest: &'a Path,
    signed: IntegrityDigest,
}

fn publish_signed_image(params: PublishSignedParams<'_>) -> Result<()> {
    let PublishSignedParams {
        stage,
        dest,
        signed,
    } = params;
    reject_symlink(dest)?;
    let tmp = resign_sidecar(dest, "publish")?;
    if let Err(err) = copy_regular_file(stage, &tmp) {
        let _ = std::fs::remove_file(&tmp);
        return Err(err);
    }
    if digest_file(&tmp)? != signed {
        let _ = std::fs::remove_file(&tmp);
        return Err(Error::Internal(format!(
            "signed image stage digest mismatch: {}",
            dest.display()
        )));
    }
    if let Err(err) = replace_published_file(&tmp, dest) {
        let _ = std::fs::remove_file(&tmp);
        return Err(err);
    }
    if digest_file(dest)? != signed {
        return Err(Error::Internal(format!(
            "signed image publish digest mismatch: {}",
            dest.display()
        )));
    }
    Ok(())
}

fn replace_published_file(tmp: &Path, dest: &Path) -> Result<()> {
    reject_symlink(dest)?;
    let bak = resign_sidecar(dest, "swap")?;
    let had_dest = dest.exists();
    if had_dest {
        std::fs::rename(dest, &bak).map_err(Error::Io)?;
    }
    if let Err(err) = std::fs::rename(tmp, dest) {
        if had_dest {
            let _ = std::fs::rename(&bak, dest);
        }
        return Err(Error::Io(err));
    }
    if had_dest {
        let _ = std::fs::remove_file(&bak);
    }
    Ok(())
}

fn resign_sidecar(path: &Path, tag: &str) -> Result<PathBuf> {
    let mut rand = [0u8; 8];
    getrandom::getrandom(&mut rand)
        .map_err(|err| Error::Io(std::io::Error::other(format!("getrandom failed: {err}"))))?;
    let mut hex = String::with_capacity(16);
    let mut index = 0usize;
    while index < rand.len() {
        let Some(byte) = rand.get(index) else {
            break;
        };
        index = index.saturating_add(1);
        hex.push_str(&format!("{byte:02x}"));
    }
    let mut name = path
        .file_name()
        .map(|s| s.to_os_string())
        .unwrap_or_default();
    name.push(format!(".resign.{tag}.{hex}"));
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    Ok(parent.join(name))
}

struct IntegrityPolicyRestore {
    previous: IntegrityPolicy,
}

impl Drop for IntegrityPolicyRestore {
    fn drop(&mut self) {
        set_integrity_policy(self.previous.clone());
    }
}

fn reexec_current_process(artifact: &Path) -> Result<()> {
    if !artifact.exists() {
        return Err(Error::Internal(format!(
            "refusing re-exec: restored artifact is missing ({})",
            artifact.display()
        )));
    }
    let exe = artifact.to_path_buf();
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

/// Host-specific post-restore step required before re-exec on some platforms.
///
/// Currently only Apple platforms need a local `codesign` refresh after the
/// on-disk image is rewritten; every other target is a no-op.
fn refresh_executable_signature_if_required(path: &Path) -> Result<()> {
    #[cfg(target_os = "macos")]
    {
        // `--` so a path whose final component starts with `-` cannot be
        // parsed as codesign flags (argv injection).
        let status = std::process::Command::new("/usr/bin/codesign")
            .args([
                "--force",
                "--sign",
                "-",
                "--preserve-metadata=identifier,entitlements,flags,runtime",
                "--",
            ])
            .arg(path)
            .status()
            .map_err(Error::Io)?;
        if !status.success() {
            // A previously signed image must keep identifier/entitlements/runtime.
            // Plain ad-hoc is only for unsigned or non-Mach-O fixtures.
            let signed = std::process::Command::new("/usr/bin/codesign")
                .args(["-dv", "--"])
                .arg(path)
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
            if signed {
                return Err(Error::Io(std::io::Error::other(format!(
                    "codesign refresh failed to preserve signature metadata for {}",
                    path.display()
                ))));
            }
            let retry = std::process::Command::new("/usr/bin/codesign")
                .args(["--force", "--sign", "-", "--"])
                .arg(path)
                .status()
                .map_err(Error::Io)?;
            if !retry.success() {
                return Err(Error::Io(std::io::Error::other(format!(
                    "codesign refresh failed for {}",
                    path.display()
                ))));
            }
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = path;
    }
    Ok(())
}
