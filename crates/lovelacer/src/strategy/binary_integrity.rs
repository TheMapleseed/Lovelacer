//! Binary integrity strategy (stub for phase 4).

use super::{FaultEvent, HealContext, HealStrategy, StrategyOutcome};
use crate::config::StrategyKind;
use crate::error::{Error, Result};
/// Detect corruption and repair or re-exec a known-good image.
///
/// Stubbed in v1.
#[derive(Debug, Default)]
pub struct BinaryIntegrity {
    force_enable: bool,
}

impl BinaryIntegrity {
    /// Create the stubbed strategy.
    pub fn new() -> Self {
        Self::default()
    }

    /// Whether a non-stub implementation is available.
    pub fn is_implemented(&self) -> bool {
        self.force_enable
    }
}

impl HealStrategy for BinaryIntegrity {
    fn name(&self) -> &'static str {
        "binary_integrity"
    }

    fn kind(&self) -> StrategyKind {
        StrategyKind::BinaryIntegrity
    }

    fn run(&self, _ctx: &mut HealContext) -> Result<StrategyOutcome> {
        Err(Error::StrategyUnavailable(
            "binary_integrity is not implemented in this release".into(),
        ))
    }

    fn heal(&self, event: FaultEvent<'_>) -> Result<()> {
        Err(Error::Internal(format!(
            "binary_integrity heal invoked on stub: {}",
            event.fault
        )))
    }
}
