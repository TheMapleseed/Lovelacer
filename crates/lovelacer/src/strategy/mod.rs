//! Heal strategies and the strategy registry.

mod binary_integrity;
mod checkpoint;
mod contracts;
mod subprocess;

pub use binary_integrity::BinaryIntegrity;
pub use checkpoint::CheckpointRollback;
pub use contracts::ContractsRecovery;
pub use subprocess::SubprocessSupervisor;

use crate::config::StrategyKind;
use crate::error::{Error, Result};
use crate::fault::Fault;
use crate::unit::UnitId;
use std::time::{Duration, Instant};

/// Per-unit heal state tracked by the policy engine.
#[derive(Debug, Clone)]
pub struct HealContext {
    /// Unit being supervised.
    pub unit: UnitId,
    /// Remaining restart attempts before terminal policy.
    pub restart_budget: u32,
    /// Restarts already performed.
    pub restart_count: u32,
    /// Last observed fault, if any.
    pub last_fault: Option<Fault>,
    /// When this context was created.
    pub started_at: Instant,
    /// Optional backoff between restarts.
    pub backoff: Duration,
}

impl HealContext {
    /// Create a new context for `unit` with the given restart budget.
    pub fn new(unit: UnitId, restart_budget: u32) -> Self {
        Self {
            unit,
            restart_budget,
            restart_count: 0,
            last_fault: None,
            started_at: Instant::now(),
            backoff: Duration::from_millis(50),
        }
    }

    /// Whether another restart is allowed.
    pub fn can_restart(&self) -> bool {
        self.restart_count < self.restart_budget
    }

    /// Record a fault and consume one restart slot.
    pub fn record_fault(&mut self, fault: Fault) {
        self.last_fault = Some(fault);
        self.restart_count = self.restart_count.saturating_add(1);
    }
}

/// Outcome of a single strategy run attempt.
#[derive(Debug)]
pub enum StrategyOutcome {
    /// Unit completed successfully.
    Success,
    /// Unit faulted; engine should attempt heal/restart.
    Faulted(Fault),
}

/// Parameters for fault observation / heal (≤2 args including ``self``).
pub struct FaultEvent<'a> {
    /// Mutable heal context for the unit.
    pub ctx: &'a mut HealContext,
    /// Fault being handled.
    pub fault: &'a Fault,
}

/// Pluggable heal strategy.
pub trait HealStrategy: Send + Sync {
    /// Human-readable strategy name.
    fn name(&self) -> &'static str;

    /// Strategy kind discriminant.
    fn kind(&self) -> StrategyKind;

    /// Prepare resources before the first run.
    fn prepare(&self, _ctx: &mut HealContext) -> Result<()> {
        Ok(())
    }

    /// Execute one attempt of the protected unit.
    fn run(&self, ctx: &mut HealContext) -> Result<StrategyOutcome>;

    /// Observe a fault (metrics / logging hooks).
    fn on_fault(&self, _event: FaultEvent<'_>) -> Result<()> {
        Ok(())
    }

    /// Attempt to heal after a fault (kill child, restore checkpoint, etc.).
    ///
    /// Returns `Ok(())` if the unit may be retried.
    fn heal(&self, event: FaultEvent<'_>) -> Result<()>;

    /// Release strategy resources.
    fn shutdown(&self, _ctx: &mut HealContext) -> Result<()> {
        Ok(())
    }
}

/// Registry of available strategies.
pub struct StrategyRegistry {
    subprocess: SubprocessSupervisor,
    contracts: ContractsRecovery,
    checkpoint: CheckpointRollback,
    integrity: BinaryIntegrity,
}

impl StrategyRegistry {
    /// Build the default registry with the real supervisor and stubs.
    pub fn new() -> Self {
        Self {
            subprocess: SubprocessSupervisor::new(),
            contracts: ContractsRecovery::new(),
            checkpoint: CheckpointRollback::new(),
            integrity: BinaryIntegrity::new(),
        }
    }

    /// Resolve a strategy by kind.
    pub fn get(&self, kind: StrategyKind) -> Result<&dyn HealStrategy> {
        match kind {
            StrategyKind::SubprocessSupervisor => Ok(&self.subprocess),
            StrategyKind::ContractsRecovery => {
                if self.contracts.is_implemented() {
                    Ok(&self.contracts)
                } else {
                    Err(Error::StrategyUnavailable(
                        "contracts_recovery is stubbed in this release; configure subprocess_supervisor or wait for phase 2"
                            .into(),
                    ))
                }
            }
            StrategyKind::CheckpointRollback => {
                if self.checkpoint.is_implemented() {
                    Ok(&self.checkpoint)
                } else {
                    Err(Error::StrategyUnavailable(
                        "checkpoint_rollback is stubbed in this release; configure subprocess_supervisor or wait for phase 3"
                            .into(),
                    ))
                }
            }
            StrategyKind::BinaryIntegrity => {
                if self.integrity.is_implemented() {
                    Ok(&self.integrity)
                } else {
                    Err(Error::StrategyUnavailable(
                        "binary_integrity is stubbed in this release; configure subprocess_supervisor or wait for phase 4"
                            .into(),
                    ))
                }
            }
        }
    }
}

impl Default for StrategyRegistry {
    fn default() -> Self {
        Self::new()
    }
}
