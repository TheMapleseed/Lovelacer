//! Checkpoint / rollback strategy.

use super::{FaultEvent, HealContext, HealStrategy, StrategyOutcome};
use crate::checkpoint_registry::{restore_checkpoint, take_checkpoint};
use crate::config::StrategyKind;
use crate::error::{Error, Result};
use crate::fault::{Fault, FaultKind};
use crate::unit::{self, take_reported};
use std::thread;

/// Snapshot state before run; restore on fault, then retry.
#[derive(Debug, Default)]
pub struct CheckpointRollback;

impl CheckpointRollback {
    /// Create the strategy.
    pub fn new() -> Self {
        Self
    }

    /// Strategy is fully implemented.
    pub fn is_implemented(&self) -> bool {
        true
    }
}

impl HealStrategy for CheckpointRollback {
    fn name(&self) -> &'static str {
        "checkpoint_rollback"
    }

    fn kind(&self) -> StrategyKind {
        StrategyKind::CheckpointRollback
    }

    fn prepare(&self, ctx: &mut HealContext) -> Result<()> {
        take_checkpoint(ctx.unit.as_str())
    }

    fn run(&self, ctx: &mut HealContext) -> Result<StrategyOutcome> {
        match unit::run_registered(ctx.unit.as_str()) {
            Ok(()) => Ok(StrategyOutcome::Success),
            Err(err) => map_reported(err),
        }
    }

    fn heal(&self, event: FaultEvent<'_>) -> Result<()> {
        restore_checkpoint(event.ctx.unit.as_str())?;
        // Refresh checkpoint after successful restore so the next attempt has a baseline.
        take_checkpoint(event.ctx.unit.as_str())?;
        event.ctx.record_fault(event.fault.clone());
        if !event.ctx.backoff.is_zero() {
            thread::sleep(event.ctx.backoff);
        }
        Ok(())
    }
}

fn map_reported(err: Error) -> Result<StrategyOutcome> {
    if let Some(msg) = take_reported(&err) {
        return Ok(StrategyOutcome::Faulted(Fault::new(
            FaultKind::Reported,
            msg.to_string(),
        )));
    }
    if matches!(err, Error::UnknownUnit(_)) {
        return Err(err);
    }
    Ok(StrategyOutcome::Faulted(Fault::new(
        FaultKind::RecoveryFailed,
        err.to_string(),
    )))
}
