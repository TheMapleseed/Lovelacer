//! Engine configuration: builder fields and KDL loading.

use crate::error::{Error, Result};
use kdl::{KdlDocument, KdlNode};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Available heal strategies.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum StrategyKind {
    /// Kill failed worker subprocess and restart (default).
    #[default]
    SubprocessSupervisor,
    /// Ada-style contracts with recovery handlers.
    ContractsRecovery,
    /// Checkpoint / rollback.
    CheckpointRollback,
    /// Binary integrity repair / restore known-good.
    BinaryIntegrity,
}

impl StrategyKind {
    /// Parse a strategy name from config text.
    pub fn parse(name: &str) -> Result<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "subprocess_supervisor" | "subprocess" | "supervisor" | "default" => {
                Ok(Self::SubprocessSupervisor)
            }
            "contracts_recovery" | "contracts" => Ok(Self::ContractsRecovery),
            "checkpoint_rollback" | "checkpoint" | "rollback" => Ok(Self::CheckpointRollback),
            "binary_integrity" | "integrity" => Ok(Self::BinaryIntegrity),
            other => Err(Error::Config(format!("unknown strategy '{other}'"))),
        }
    }

    /// Canonical KDL / config name.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::SubprocessSupervisor => "subprocess_supervisor",
            Self::ContractsRecovery => "contracts_recovery",
            Self::CheckpointRollback => "checkpoint_rollback",
            Self::BinaryIntegrity => "binary_integrity",
        }
    }
}

/// What happens when the restart budget is exhausted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum TerminalPolicy {
    /// Abort the entire process (default).
    #[default]
    AbortProcess,
    /// Return an error to the caller (`Result` / C status code).
    ReturnError,
    /// Disable the failed unit and continue.
    Degrade,
}

impl TerminalPolicy {
    /// Parse a terminal policy name from config text.
    pub fn parse(name: &str) -> Result<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "abort" | "abort_process" | "abort-process" => Ok(Self::AbortProcess),
            "return_error" | "return-error" | "error" => Ok(Self::ReturnError),
            "degrade" | "degraded" => Ok(Self::Degrade),
            other => Err(Error::Config(format!("unknown terminal policy '{other}'"))),
        }
    }

    /// Canonical name.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AbortProcess => "abort_process",
            Self::ReturnError => "return_error",
            Self::Degrade => "degrade",
        }
    }
}

/// Full engine configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineConfig {
    /// Heal strategy to use.
    pub strategy: StrategyKind,
    /// Maximum restart attempts per unit run.
    pub restart_budget: u32,
    /// Terminal policy after budget exhaustion.
    pub terminal: TerminalPolicy,
    /// Backoff between restarts.
    pub backoff: Duration,
    /// When strategy is subprocess, run in-process instead (testing).
    pub in_process: bool,
    /// Sliding restart window (`Duration::ZERO` disables rate limiting).
    pub restart_window: Duration,
    /// Max restarts allowed inside [`Self::restart_window`].
    pub restart_window_max: u32,
    /// Optional worker executable for subprocess strategy.
    pub worker_exe: Option<PathBuf>,
    /// Max wall time for a worker run before hang kill.
    ///
    /// [`Duration::ZERO`] disables hang detection (wait until the child exits).
    pub hang_timeout: Duration,
    /// After a hang, wait this long after SIGTERM before SIGKILL (Unix).
    pub kill_grace: Duration,
    /// When non-empty, integrity / worker / self-heal paths must stay under
    /// one of these roots (after canonicalize). Empty is unrestricted only
    /// when [`Self::allow_unrestricted_paths`] is true (Rust builder / C empty
    /// list / env opt-in); otherwise [`normalize_path_policy`] always fills
    /// exe-parent defaults so confinement is never silently skipped.
    pub allowed_path_roots: Vec<PathBuf>,
    /// Trusted-host opt-in: empty [`Self::allowed_path_roots`] stays unrestricted.
    /// Not selectable from KDL. The Rust builder sets this when roots are left
    /// empty; C empty root lists set it; env uses [`crate::ENV_ALLOW_UNRESTRICTED_PATHS`].
    pub allow_unrestricted_paths: bool,
    /// When set, [`crate::Engine::from_config`] runs self-heal against this
    /// known-good image before returning.
    pub self_heal_known_good: Option<PathBuf>,
    /// Optional artifact path for bootstrap self-heal (defaults to current exe).
    pub self_heal_artifact: Option<PathBuf>,
    /// Optional config path verified during bootstrap self-heal.
    pub self_heal_config: Option<PathBuf>,
    /// Re-exec after self-heal restores a corrupted image (default true when
    /// self-heal is enabled via KDL).
    pub self_heal_reexec: bool,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            strategy: StrategyKind::SubprocessSupervisor,
            restart_budget: 3,
            terminal: TerminalPolicy::AbortProcess,
            backoff: Duration::from_millis(50),
            in_process: false,
            restart_window: Duration::ZERO,
            restart_window_max: 0,
            worker_exe: None,
            hang_timeout: Duration::ZERO,
            kill_grace: Duration::from_millis(200),
            allowed_path_roots: Vec::new(),
            allow_unrestricted_paths: false,
            self_heal_known_good: None,
            self_heal_artifact: None,
            self_heal_config: None,
            self_heal_reexec: true,
        }
    }
}

/// Load configuration from a KDL file path.
pub fn load_kdl(path: impl AsRef<Path>) -> Result<EngineConfig> {
    let text = std::fs::read_to_string(path).map_err(Error::Io)?;
    load_kdl_str(&text)
}

/// Load configuration from a KDL document string.
pub fn load_kdl_str(text: &str) -> Result<EngineConfig> {
    let doc: KdlDocument = text
        .parse()
        .map_err(|err| Error::Config(format!("KDL parse error: {err}")))?;
    let mut cfg = EngineConfig::default();

    for node in doc.nodes() {
        match node.name().value() {
            "lovelacer" => apply_lovelacer_node(node, &mut cfg)?,
            other => apply_config_field(ConfigFieldArgs {
                name: other,
                node,
                cfg: &mut cfg,
            })?,
        }
    }
    finalize_kdl_path_policy(&mut cfg)?;
    Ok(cfg)
}

/// File-sourced KDL is an untrusted channel relative to the Rust builder API.
///
/// When `self_heal` or `worker_exe` is set and no roots were given, confine to
/// the current executable's parent. Unrestricted mode and `in_process #true`
/// are **not** selectable from KDL (in-band bypass); use the Rust builder, C
/// API, or [`crate::ENV_ALLOW_UNRESTRICTED_PATHS`] out of band.
fn finalize_kdl_path_policy(cfg: &mut EngineConfig) -> Result<()> {
    // KDL must not self-authorize unrestricted roots or isolation bypass.
    cfg.allow_unrestricted_paths = false;
    if cfg.in_process {
        return Err(Error::Config(
            "in_process #true is not permitted in KDL (in-band isolation bypass); \
             use the Rust builder or C LovelacerConfig.in_process out of band"
                .into(),
        ));
    }
    normalize_path_policy(cfg)
}

/// Apply path-allowlist policy shared by KDL load and [`crate::Engine::from_config`].
///
/// * Non-empty roots must be absolute and confining (not `/` / drive root).
/// * Empty roots + `allow_unrestricted_paths` ⇒ leave unrestricted.
/// * Empty roots + confined ⇒ default to exe-parent roots (so
///   `allow_unrestricted_paths = false` never silently skips path checks).
pub fn normalize_path_policy(cfg: &mut EngineConfig) -> Result<()> {
    if !cfg.allowed_path_roots.is_empty() {
        crate::paths::require_confining_roots(&cfg.allowed_path_roots)
            .map_err(|err| Error::Config(format!("allowed_path_root: {err}")))?;
        // Explicit roots always mean confined mode.
        cfg.allow_unrestricted_paths = false;
        return Ok(());
    }
    if cfg.allow_unrestricted_paths {
        return Ok(());
    }
    cfg.allowed_path_roots = crate::paths::default_self_heal_path_roots()?;
    Ok(())
}

fn apply_lovelacer_node(node: &KdlNode, cfg: &mut EngineConfig) -> Result<()> {
    if let Some(children) = node.children() {
        for child in children.nodes() {
            apply_config_field(ConfigFieldArgs {
                name: child.name().value(),
                node: child,
                cfg,
            })?;
        }
    }
    Ok(())
}

struct ConfigFieldArgs<'a> {
    name: &'a str,
    node: &'a KdlNode,
    cfg: &'a mut EngineConfig,
}

fn apply_config_field(args: ConfigFieldArgs<'_>) -> Result<()> {
    let ConfigFieldArgs { name, node, cfg } = args;
    match name {
        "strategy" => {
            if let Some(entry) = node.entries().first() {
                if let Some(s) = entry.value().as_string() {
                    cfg.strategy = StrategyKind::parse(s)?;
                }
            }
        }
        "restart_budget" => {
            cfg.restart_budget = entry_u32(node, "restart_budget")?;
        }
        "terminal" => {
            if let Some(entry) = node.entries().first() {
                if let Some(s) = entry.value().as_string() {
                    cfg.terminal = TerminalPolicy::parse(s)?;
                }
            }
        }
        "backoff_ms" => {
            let ms = entry_u32(node, "backoff_ms")?;
            cfg.backoff = Duration::from_millis(u64::from(ms));
        }
        "in_process" => {
            let yes = entry_bool(node, "in_process")?;
            if yes {
                return Err(Error::Config(
                    "in_process #true is not permitted in KDL (in-band isolation bypass); \
                     use the Rust builder or C LovelacerConfig.in_process out of band"
                        .into(),
                ));
            }
            cfg.in_process = false;
        }
        "restart_window_ms" => {
            let ms = entry_u32(node, "restart_window_ms")?;
            cfg.restart_window = Duration::from_millis(u64::from(ms));
        }
        "restart_window_max" => {
            cfg.restart_window_max = entry_u32(node, "restart_window_max")?;
        }
        "worker_exe" => {
            if let Some(entry) = node.entries().first() {
                if let Some(s) = entry.value().as_string() {
                    cfg.worker_exe = Some(PathBuf::from(s));
                }
            }
        }
        "hang_timeout_ms" => {
            let ms = entry_u32(node, "hang_timeout_ms")?;
            cfg.hang_timeout = Duration::from_millis(u64::from(ms));
        }
        "kill_grace_ms" => {
            let ms = entry_u32(node, "kill_grace_ms")?;
            cfg.kill_grace = Duration::from_millis(u64::from(ms));
        }
        "allowed_path_root" => {
            if let Some(entry) = node.entries().first() {
                if let Some(s) = entry.value().as_string() {
                    let root = PathBuf::from(s);
                    crate::paths::require_confining_root(&root)
                        .map_err(|err| Error::Config(format!("allowed_path_root: {err}")))?;
                    cfg.allowed_path_roots.push(root);
                }
            }
        }
        "allow_unrestricted_paths" => {
            return Err(Error::Config(
                "allow_unrestricted_paths is not permitted in KDL (in-band bypass); \
                 set allowed_path_root explicitly, or use the Rust/C/env unrestricted opt-in"
                    .into(),
            ));
        }
        "self_heal" => apply_self_heal_node(node, cfg)?,
        other => {
            return Err(Error::Config(format!("unknown config node '{other}'")));
        }
    }
    Ok(())
}

fn apply_self_heal_node(node: &KdlNode, cfg: &mut EngineConfig) -> Result<()> {
    // Allow `self_heal "/path/to/known_good"` as a shorthand.
    if let Some(entry) = node.entries().first() {
        if let Some(s) = entry.value().as_string() {
            cfg.self_heal_known_good = Some(PathBuf::from(s));
        }
    }
    if let Some(children) = node.children() {
        for child in children.nodes() {
            match child.name().value() {
                "known_good" => {
                    if let Some(entry) = child.entries().first() {
                        if let Some(s) = entry.value().as_string() {
                            cfg.self_heal_known_good = Some(PathBuf::from(s));
                        }
                    }
                }
                "reexec_after_restore" => {
                    cfg.self_heal_reexec = entry_bool(child, "reexec_after_restore")?;
                }
                "artifact" => {
                    if let Some(entry) = child.entries().first() {
                        if let Some(s) = entry.value().as_string() {
                            cfg.self_heal_artifact = Some(PathBuf::from(s));
                        }
                    }
                }
                "config" => {
                    if let Some(entry) = child.entries().first() {
                        if let Some(s) = entry.value().as_string() {
                            cfg.self_heal_config = Some(PathBuf::from(s));
                        }
                    }
                }
                other => {
                    return Err(Error::Config(format!("unknown self_heal child '{other}'")));
                }
            }
        }
    }
    Ok(())
}

fn entry_u32(node: &KdlNode, label: &str) -> Result<u32> {
    let entry = node
        .entries()
        .first()
        .ok_or_else(|| Error::Config(format!("'{label}' requires a value")))?;
    entry
        .value()
        .as_integer()
        .and_then(|i| u32::try_from(i).ok())
        .ok_or_else(|| Error::Config(format!("'{label}' must be a non-negative integer")))
}

fn entry_bool(node: &KdlNode, label: &str) -> Result<bool> {
    let entry = node
        .entries()
        .first()
        .ok_or_else(|| Error::Config(format!("'{label}' requires a value")))?;
    if let Some(b) = entry.value().as_bool() {
        return Ok(b);
    }
    if let Some(s) = entry.value().as_string() {
        return match s.to_ascii_lowercase().as_str() {
            "true" | "yes" | "1" => Ok(true),
            "false" | "no" | "0" => Ok(false),
            _ => Err(Error::Config(format!("'{label}' must be a boolean"))),
        };
    }
    Err(Error::Config(format!("'{label}' must be a boolean")))
}
