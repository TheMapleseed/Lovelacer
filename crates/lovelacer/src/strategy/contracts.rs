//! Contracts + recovery strategy (stub for phase 2).

use super::{FaultEvent, HealContext, HealStrategy, StrategyOutcome};
use crate::config::StrategyKind;
use crate::error::{Error, Result};
use crate::fault::{Fault, FaultKind};

/// Ada-style pre/post/invariant checks with registered recovery paths.
///
/// Stubbed in v1: selecting this strategy via config returns
/// [`Error::StrategyUnavailable`] unless `force_enable` is set for experiments.
#[derive(Debug, Default)]
pub struct ContractsRecovery {
    force_enable: bool,
}

impl ContractsRecovery {
    /// Create the stubbed strategy.
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether a non-stub implementation is available.
    pub fn is_implemented(&self) -> bool {
        self.force_enable
    }
}

impl HealStrategy for ContractsRecovery {
    fn name(&self) -> &'static str {
        "contracts_recovery"
    }

    fn kind(&self) -> StrategyKind {
        StrategyKind::ContractsRecovery
    }

    fn run(&self, _ctx: &mut HealContext) -> Result<StrategyOutcome> {
        Err(Error::StrategyUnavailable(
            "contracts_recovery is not implemented in this release".into(),
        ))
    }

    fn heal(&self, event: FaultEvent<'_>) -> Result<()> {
        Err(Error::Internal(format!(
            "contracts_recovery heal invoked on stub: {}",
            event.fault
        )))
    }
}

/// Placeholder so the stub type references FaultKind in docs/tests.
#[allow(dead_code)]
fn _stub_fault() -> Fault {
    Fault::new(FaultKind::RecoveryFailed, "contracts stub")
}
