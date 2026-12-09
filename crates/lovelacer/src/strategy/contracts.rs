//! Ada-style contracts + recovery strategy.

use super::{FaultEvent, HealContext, HealStrategy, StrategyOutcome};
use crate::class_contracts::{ClassContractPhase, eval_class_contracts};
use crate::config::StrategyKind;
use crate::contract_registry::{eval_predicate, get_contract};
use crate::error::{Error, Result};
use crate::fault::{Fault, FaultKind};
use crate::unit::{self, take_reported};
use std::thread;

/// Contracts strategy: precondition → unit → postcondition → invariant.
///
/// On fault, an optional recovery handler runs before the next attempt.
#[derive(Debug, Default)]
pub struct ContractsRecovery;

impl ContractsRecovery {
    /// Create the strategy.
    pub fn new() -> Self {
        Self
    }

    /// Strategy is fully implemented.
    pub fn is_implemented(&self) -> bool {
        true
    }
}

impl HealStrategy for ContractsRecovery {
    fn name(&self) -> &'static str {
        "contracts_recovery"
    }

    fn kind(&self) -> StrategyKind {
        StrategyKind::ContractsRecovery
    }

    fn run(&self, ctx: &mut HealContext) -> Result<StrategyOutcome> {
        let unit = ctx.unit.as_str();
        let contract = get_contract(unit);
        if let Some(ref contract) = contract {
            if let Err(err) = eval_predicate("precondition", contract.precondition) {
                return map_reported(err);
            }
        }
        if let Err(err) = eval_class_contracts(unit, ClassContractPhase::Pre) {
            return map_reported(err);
        }

        match unit::run_registered(unit) {
            Ok(()) => {}
            Err(err) => return map_reported(err),
        }

        if let Some(ref contract) = contract {
            if let Err(err) = eval_predicate("postcondition", contract.postcondition) {
                return map_reported(err);
            }
            if let Err(err) = eval_predicate("invariant", contract.invariant) {
                return map_reported(err);
            }
        }
        if let Err(err) = eval_class_contracts(unit, ClassContractPhase::Post) {
            return map_reported(err);
        }
        if let Err(err) = eval_class_contracts(unit, ClassContractPhase::Invariant) {
            return map_reported(err);
        }

        Ok(StrategyOutcome::Success)
    }

    fn heal(&self, event: FaultEvent<'_>) -> Result<()> {
        let unit = event.ctx.unit.as_str();
        if let Some(contract) = get_contract(unit) {
            if let Some(recovery) = contract.recovery {
                recovery().map_err(|message| {
                    Error::Internal(format!("reported:contract recovery failed: {message}"))
                })?;
            }
        }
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
        FaultKind::UnexpectedDeath,
        err.to_string(),
    )))
}
