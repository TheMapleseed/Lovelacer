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
use crate::error::Result;
use crate::fault::Fault;
use crate::unit::UnitId;
use std::collections::VecDeque;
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
    /// Sliding window length for rate-limited restarts (`Duration::ZERO` disables).
    pub restart_window: Duration,
    /// Max restarts allowed inside [`Self::restart_window`].
    pub restart_window_max: u32,
    /// Timestamps of restarts inside the active window.
    restart_times: VecDeque<Instant>,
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
            restart_window: Duration::ZERO,
            restart_window_max: 0,
            restart_times: VecDeque::new(),
        }
    }

    /// Whether another restart is allowed by budget and optional rate window.
    pub fn can_restart(&self) -> bool {
        if self.restart_count >= self.restart_budget {
            return false;
        }
        if self.restart_window.is_zero() || self.restart_window_max == 0 {
            return true;
        }
        let now = Instant::now();
        let recent = self
            .restart_times
            .iter()
            .filter(|stamp| now.duration_since(**stamp) <= self.restart_window)
            .count();
        (recent as u32) < self.restart_window_max
    }

    /// Record a fault and consume one restart slot.
    pub fn record_fault(&mut self, fault: Fault) {
        self.last_fault = Some(fault);
        self.restart_count = self.restart_count.saturating_add(1);
        let now = Instant::now();
        self.restart_times.push_back(now);
        if !self.restart_window.is_zero() {
            while self
                .restart_times
                .front()
                .is_some_and(|stamp| now.duration_since(*stamp) > self.restart_window)
            {
                self.restart_times.pop_front();
            }
        }
        // Bound memory even if window is large.
        const MAX_RESTART_TIMESTAMPS: usize = 1024;
        while self.restart_times.len() > MAX_RESTART_TIMESTAMPS {
            self.restart_times.pop_front();
        }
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
    /// Build the registry with all implemented strategies.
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
            StrategyKind::ContractsRecovery => Ok(&self.contracts),
            StrategyKind::CheckpointRollback => Ok(&self.checkpoint),
            StrategyKind::BinaryIntegrity => Ok(&self.integrity),
        }
    }
}

impl Default for StrategyRegistry {
    fn default() -> Self {
        Self::new()
    }
}
