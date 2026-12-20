//! Policy engine: select strategy, run units, apply terminal policy.

use crate::config::{EngineConfig, StrategyKind, TerminalPolicy, load_kdl, normalize_path_policy};
use crate::error::{Error, Result};
use crate::fault_history::{RecordFaultParams, record_fault};
use crate::mode::{ModeRequest, SystemMode, request_mode};
use crate::self_heal::{SelfHealConfig, SelfHealReport, run_self_heal};
use crate::strategy::{
    FaultEvent, HealContext, HealStrategy, StrategyOutcome, StrategyRegistry, SubprocessSupervisor,
};
use crate::unit::{UnitId, try_run_as_worker};
use std::path::{Path, PathBuf};

/// Parameters for [`EngineBuilder::restart_window`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RestartWindowParams {
    /// Sliding window length.
    pub window: std::time::Duration,
    /// Maximum restarts inside the window.
    pub max: u32,
}

/// Outcome of a supervised unit run after heal attempts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunOutcome {
    /// Unit completed successfully (possibly after restarts).
    Success {
        /// How many restarts were required.
        restarts: u32,
    },
    /// Unit was disabled after budget exhaustion under [`TerminalPolicy::Degrade`].
    Degraded {
        /// Restarts performed before degrade.
        restarts: u32,
        /// Last fault message.
        detail: String,
    },
}

/// Per-unit result from [`Engine::run_units`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnitRunResult {
    /// Unit name.
    pub unit: String,
    /// Outcome for that unit.
    pub outcome: RunOutcome,
}

/// Fluent builder for [`Engine`].
#[derive(Debug, Default)]
pub struct EngineBuilder {
    config: EngineConfig,
    /// `None` = fluent-builder default (empty roots ⇒ unrestricted at build).
    /// `Some` = caller set an explicit unrestricted policy; never override.
    unrestricted_explicit: Option<bool>,
}

impl EngineBuilder {
    /// Start from defaults (subprocess supervisor, budget 3, abort).
    pub fn new() -> Self {
        Self::default()
    }

    /// Replace the entire config.
    pub fn config(mut self, config: EngineConfig) -> Self {
        // Treat the provided flag as explicit so build() will not flip it.
        self.unrestricted_explicit = Some(config.allow_unrestricted_paths);
        self.config = config;
        self
    }

    /// Select heal strategy.
    pub fn strategy(mut self, strategy: StrategyKind) -> Self {
        self.config.strategy = strategy;
        self
    }

    /// Set restart budget.
    pub fn restart_budget(mut self, budget: u32) -> Self {
        self.config.restart_budget = budget;
        self
    }

    /// Set terminal policy.
    pub fn terminal(mut self, terminal: TerminalPolicy) -> Self {
        self.config.terminal = terminal;
        self
    }

    /// Set restart backoff.
    pub fn backoff(mut self, backoff: std::time::Duration) -> Self {
        self.config.backoff = backoff;
        self
    }

    /// Run subprocess strategy in-process (tests).
    pub fn in_process(mut self, yes: bool) -> Self {
        self.config.in_process = yes;
        self
    }

    /// Configure OTP-style restart rate limiting.
    pub fn restart_window(mut self, params: RestartWindowParams) -> Self {
        self.config.restart_window = params.window;
        self.config.restart_window_max = params.max;
        self
    }

    /// Override the worker executable for subprocess supervision.
    pub fn worker_exe(mut self, path: impl Into<PathBuf>) -> Self {
        self.config.worker_exe = Some(path.into());
        self
    }

    /// Max wall time for a subprocess worker before hang kill.
    ///
    /// [`std::time::Duration::ZERO`] disables hang detection.
    pub fn hang_timeout(mut self, timeout: std::time::Duration) -> Self {
        self.config.hang_timeout = timeout;
        self
    }

    /// SIGTERM→SIGKILL grace after a hang timeout (Unix).
    pub fn kill_grace(mut self, grace: std::time::Duration) -> Self {
        self.config.kill_grace = grace;
        self
    }

    /// Enable bootstrap self-heal against a known-good image.
    pub fn self_heal_known_good(mut self, path: impl Into<PathBuf>) -> Self {
        self.config.self_heal_known_good = Some(path.into());
        self
    }

    /// Override the artifact verified during bootstrap self-heal.
    pub fn self_heal_artifact(mut self, path: impl Into<PathBuf>) -> Self {
        self.config.self_heal_artifact = Some(path.into());
        self
    }

    /// Optional config path verified during bootstrap self-heal.
    pub fn self_heal_config(mut self, path: impl Into<PathBuf>) -> Self {
        self.config.self_heal_config = Some(path.into());
        self
    }

    /// Whether to re-exec after self-heal restores the image.
    pub fn self_heal_reexec(mut self, yes: bool) -> Self {
        self.config.self_heal_reexec = yes;
        self
    }

    /// Restrict integrity / worker / self-heal paths to these absolute roots.
    pub fn allowed_path_roots(mut self, roots: Vec<PathBuf>) -> Self {
        self.config.allowed_path_roots = roots;
        self.config.allow_unrestricted_paths = false;
        self.unrestricted_explicit = Some(false);
        self
    }

    /// Trusted-host opt-in: keep empty path roots unrestricted.
    ///
    /// Passing `false` is honored at [`Self::build`] (exe-parent defaults fill
    /// empty roots so path checks are never silently skipped).
    pub fn allow_unrestricted_paths(mut self, yes: bool) -> Self {
        self.config.allow_unrestricted_paths = yes;
        self.unrestricted_explicit = Some(yes);
        self
    }

    /// Load overrides from a KDL file.
    pub fn from_kdl_file(mut self, path: impl AsRef<Path>) -> Result<Self> {
        self.config = load_kdl(path)?;
        // KDL never authorizes unrestricted roots.
        self.unrestricted_explicit = Some(false);
        Ok(self)
    }

    /// Build the engine (runs configured self-heal first when enabled).
    pub fn build(mut self) -> Result<Engine> {
        if self.config.allowed_path_roots.is_empty() {
            match self.unrestricted_explicit {
                None => {
                    let needs_confine = self.config.self_heal_known_good.is_some()
                        || self.config.worker_exe.is_some();
                    if needs_confine {
                        // Derive confining roots from exe parent + configured
                        // path parents instead of fail-open unrestricted.
                        self.config.allowed_path_roots = derive_builder_path_roots(&self.config)?;
                        self.config.allow_unrestricted_paths = false;
                    } else {
                        self.config.allow_unrestricted_paths = true;
                    }
                }
                Some(yes) => self.config.allow_unrestricted_paths = yes,
            }
        }
        Engine::from_config(self.config)
    }
}

/// Absolute confining roots covering the exe parent and configured path parents.
fn derive_builder_path_roots(cfg: &EngineConfig) -> Result<Vec<PathBuf>> {
    let mut roots = crate::paths::default_self_heal_path_roots()?;
    push_confining_parent(&mut roots, cfg.worker_exe.as_deref())?;
    push_confining_parent(&mut roots, cfg.self_heal_known_good.as_deref())?;
    push_confining_parent(&mut roots, cfg.self_heal_artifact.as_deref())?;
    push_confining_parent(&mut roots, cfg.self_heal_config.as_deref())?;
    crate::paths::require_confining_roots(&roots)?;
    Ok(roots)
}

fn push_confining_parent(roots: &mut Vec<PathBuf>, path: Option<&Path>) -> Result<()> {
    let Some(path) = path else {
        return Ok(());
    };
    // Logical parent only — do not follow a final-component symlink into the
    // target's directory (that would widen the allowlist).
    let Some(parent) = crate::paths::confining_parent_of(path)? else {
        return Ok(());
    };
    if !roots.iter().any(|r| r == &parent) {
        roots.push(parent);
    }
    Ok(())
}

/// Policy engine that runs named units under a heal strategy.
pub struct Engine {
    config: EngineConfig,
    registry: StrategyRegistry,
    subprocess: SubprocessSupervisor,
}

impl Engine {
    /// Builder entry point.
    pub fn builder() -> EngineBuilder {
        EngineBuilder::new()
    }

    /// Defaults with no config file.
    pub fn with_defaults() -> Result<Self> {
        Self::from_config(EngineConfig::default())
    }

    /// Construct from an explicit config.
    ///
    /// When [`EngineConfig::self_heal_known_good`] is set, runs
    /// [`Self::self_heal`] before the engine is returned.
    ///
    /// Path policy is normalized first: empty roots without
    /// [`EngineConfig::allow_unrestricted_paths`] gain exe-parent confinement.
    pub fn from_config(mut config: EngineConfig) -> Result<Self> {
        crate::integrity::cache_running_image_digest();
        normalize_path_policy(&mut config)?;
        if let Some(known_good) = config.self_heal_known_good.clone() {
            let _ = run_self_heal(SelfHealConfig {
                known_good_path: known_good,
                artifact_path: config.self_heal_artifact.clone(),
                expected_digest: None,
                config_path: config.self_heal_config.clone(),
                expected_config_digest: None,
                reexec_after_image_restore: config.self_heal_reexec,
                restart_budget: config.restart_budget,
                allowed_path_roots: config.allowed_path_roots.clone(),
            })?;
        }
        let registry = StrategyRegistry::new();
        let _ = registry.get(config.strategy)?;
        let mut subprocess = if config.in_process {
            SubprocessSupervisor::in_process()
        } else {
            SubprocessSupervisor::new()
        };
        subprocess.worker_exe = match config.worker_exe.as_ref() {
            Some(path) => {
                crate::paths::ensure_under_roots(path, &config.allowed_path_roots)?;
                Some(crate::paths::require_worker_exe(path)?)
            }
            None => None,
        };
        subprocess.hang_timeout = config.hang_timeout;
        subprocess.kill_grace = config.kill_grace;
        Ok(Self {
            config,
            registry,
            subprocess,
        })
    }

    /// Verify/restore this process image (and optional config) using Lovelacer's
    /// own binary-integrity strategy — self-heal of the healer.
    pub fn self_heal(&self, cfg: SelfHealConfig) -> Result<SelfHealReport> {
        let _ = self;
        run_self_heal(cfg)
    }

    /// Load from KDL path, falling back to defaults if the path is missing when
    /// `optional` is true.
    pub fn from_kdl_path(path: impl AsRef<Path>, optional: bool) -> Result<Self> {
        let path = path.as_ref();
        if path.exists() {
            Self::from_config(load_kdl(path)?)
        } else if optional {
            Self::with_defaults()
        } else {
            Err(Error::Io(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                format!("config not found: {}", path.display()),
            )))
        }
    }

    /// Borrow the active config.
    pub fn config(&self) -> &EngineConfig {
        &self.config
    }

    /// If this process is a worker child, run the unit and exit.
    pub fn enter_worker_if_needed() {
        crate::integrity::cache_running_image_digest();
        let _ = try_run_as_worker();
    }

    /// Run several units sequentially under the same engine config.
    ///
    /// Hard failures (`BudgetExhausted`, I/O, …) abort the sequence. Degraded
    /// outcomes are recorded and the sequence continues.
    pub fn run_units(&self, names: &[&str]) -> Result<Vec<UnitRunResult>> {
        const MAX_UNITS: usize = 256;
        if names.len() > MAX_UNITS {
            return Err(Error::InvalidArgument(format!(
                "run_units supports at most {MAX_UNITS} units per call"
            )));
        }
        let mut out = Vec::with_capacity(names.len());
        let mut index = 0usize;
        while index < names.len() {
            let Some(name) = names.get(index) else {
                break;
            };
            let outcome = self.run_unit(*name)?;
            out.push(UnitRunResult {
                unit: (*name).to_string(),
                outcome,
            });
            index = index.saturating_add(1);
        }
        Ok(out)
    }

    /// Run a named registered unit under the configured strategy.
    pub fn run_unit(&self, name: impl Into<UnitId>) -> Result<RunOutcome> {
        let unit = name.into();
        let mut ctx = HealContext::new(unit.clone(), self.config.restart_budget);
        ctx.backoff = self.config.backoff;
        ctx.restart_window = self.config.restart_window;
        ctx.restart_window_max = self.config.restart_window_max;

        let strategy: &dyn HealStrategy =
            if self.config.strategy == StrategyKind::SubprocessSupervisor {
                &self.subprocess
            } else {
                self.registry.get(self.config.strategy)?
            };

        strategy.prepare(&mut ctx)?;

        // Power of 10 Rule 2: named upper bound (initial attempt + restart budget).
        let max_attempts = self.config.restart_budget.saturating_add(1);
        let mut attempt_index = 0u32;
        while attempt_index < max_attempts {
            attempt_index = attempt_index.saturating_add(1);
            match strategy.run(&mut ctx)? {
                StrategyOutcome::Success => {
                    strategy.shutdown(&mut ctx)?;
                    return Ok(RunOutcome::Success {
                        restarts: ctx.restart_count,
                    });
                }
                StrategyOutcome::Faulted(fault) => {
                    record_fault(RecordFaultParams {
                        unit: ctx.unit.as_str(),
                        fault: &fault,
                    });
                    strategy.on_fault(FaultEvent {
                        ctx: &mut ctx,
                        fault: &fault,
                    })?;
                    if attempt_index < max_attempts && ctx.can_restart() {
                        strategy.heal(FaultEvent {
                            ctx: &mut ctx,
                            fault: &fault,
                        })?;
                        continue;
                    }
                    ctx.last_fault = Some(fault.clone());
                    strategy.shutdown(&mut ctx)?;
                    return self.apply_terminal(TerminalApplication {
                        ctx: &ctx,
                        fault: &fault,
                    });
                }
            }
        }

        Err(Error::Internal(
            "heal loop exited without success or terminal policy".into(),
        ))
    }

    fn apply_terminal(&self, args: TerminalApplication<'_>) -> Result<RunOutcome> {
        let detail = args.fault.to_string();
        match self.config.terminal {
            TerminalPolicy::AbortProcess => {
                eprintln!(
                    "lovelacer: restart budget exhausted for unit '{}': {detail}",
                    args.ctx.unit
                );
                std::process::abort();
            }
            TerminalPolicy::ReturnError => Err(Error::BudgetExhausted {
                unit: args.ctx.unit.0.clone(),
                detail,
            }),
            TerminalPolicy::Degrade => {
                let _ = request_mode(ModeRequest {
                    mode: SystemMode::Degraded,
                    allow_upgrade: false,
                });
                Ok(RunOutcome::Degraded {
                    restarts: args.ctx.restart_count,
                    detail,
                })
            }
        }
    }
}

/// Arguments for terminal-policy application (≤2 parameters including ``self``).
struct TerminalApplication<'a> {
    ctx: &'a HealContext,
    fault: &'a crate::fault::Fault,
}
