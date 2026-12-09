//! Checkpoint / rollback strategy (stub for phase 3).

use super::{FaultEvent, HealContext, HealStrategy, StrategyOutcome};
use crate::config::StrategyKind;
use crate::error::{Error, Result};
/// Snapshot state and restore on fault.
///
/// Stubbed in v1.
#[derive(Debug, Default)]
pub struct CheckpointRollback {
    force_enable: bool,
}

impl CheckpointRollback {
    /// Create the stubbed strategy.
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether a non-stub implementation is available.
    pub fn is_implemented(&self) -> bool {
        self.force_enable
    }
}

impl HealStrategy for CheckpointRollback {
    fn name(&self) -> &'static str {
        "checkpoint_rollback"
    }

    fn kind(&self) -> StrategyKind {
        StrategyKind::CheckpointRollback
    }

    fn run(&self, _ctx: &mut HealContext) -> Result<StrategyOutcome> {
        Err(Error::StrategyUnavailable(
            "checkpoint_rollback is not implemented in this release".into(),
        ))
    }

    fn heal(&self, event: FaultEvent<'_>) -> Result<()> {
        Err(Error::Internal(format!(
            "checkpoint_rollback heal invoked on stub: {}",
            event.fault
        )))
    }
}
