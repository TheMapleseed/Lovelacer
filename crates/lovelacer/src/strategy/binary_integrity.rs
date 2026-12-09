//! Binary / artifact integrity strategy.

use super::{FaultEvent, HealContext, HealStrategy, StrategyOutcome};
use crate::config::StrategyKind;
use crate::error::{Error, Result};
use crate::fault::{Fault, FaultKind};
use crate::integrity::{prepare_digest, restore_from_known_good, verify_artifact};
use crate::unit::{self, take_reported};
use std::thread;

/// Verify artifact digest before the unit runs; restore known-good on heal.
#[derive(Debug, Default)]
pub struct BinaryIntegrity;

impl BinaryIntegrity {
    /// Create the strategy.
    pub fn new() -> Self {
        Self
    }

    /// Strategy is fully implemented.
    pub fn is_implemented(&self) -> bool {
        true
    }
}

impl HealStrategy for BinaryIntegrity {
    fn name(&self) -> &'static str {
        "binary_integrity"
    }

    fn kind(&self) -> StrategyKind {
        StrategyKind::BinaryIntegrity
    }

    fn prepare(&self, _ctx: &mut HealContext) -> Result<()> {
        let _ = prepare_digest()?;
        Ok(())
    }

    fn run(&self, ctx: &mut HealContext) -> Result<StrategyOutcome> {
        if let Err(err) = verify_artifact() {
            return map_reported(err);
        }
        match unit::run_registered(ctx.unit.as_str()) {
            Ok(()) => Ok(StrategyOutcome::Success),
            Err(err) => map_reported(err),
        }
    }

    fn heal(&self, event: FaultEvent<'_>) -> Result<()> {
        restore_from_known_good()?;
        event.ctx.record_fault(event.fault.clone());
        if !event.ctx.backoff.is_zero() {
            thread::sleep(event.ctx.backoff);
        }
        Ok(())
    }
}

fn map_reported(err: Error) -> Result<StrategyOutcome> {
    if let Some(msg) = take_reported(&err) {
        let kind = if msg.contains("integrity") {
            FaultKind::RecoveryFailed
        } else {
            FaultKind::Reported
        };
        return Ok(StrategyOutcome::Faulted(Fault::new(kind, msg.to_string())));
    }
    if matches!(err, Error::UnknownUnit(_)) {
        return Err(err);
    }
    Ok(StrategyOutcome::Faulted(Fault::new(
        FaultKind::RecoveryFailed,
        err.to_string(),
    )))
}
