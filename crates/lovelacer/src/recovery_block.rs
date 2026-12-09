//! Randell recovery blocks (Ada featureset D5).

use crate::error::{Error, Result};
use crate::fault::Fault;
use crate::fault_history::{RecordFaultParams, record_fault};

/// Maximum alternate bodies after the primary.
pub const MAX_RECOVERY_ALTERNATES: usize = 8;

/// Primary / alternate body — `Ok(())` means the attempt completed.
pub type RecoveryBody = fn() -> std::result::Result<(), String>;

/// Acceptance test run after a successful body.
pub type AcceptanceTest = fn() -> std::result::Result<(), String>;

/// Parameters for [`RecoveryBlock::new`].
pub struct RecoveryBlockParams {
    /// Logical name (telemetry unit).
    pub name: String,
    /// First attempt.
    pub primary: RecoveryBody,
    /// Ordered alternates (tried after primary failure or acceptance reject).
    pub alternates: &'static [RecoveryBody],
    /// Acceptance test after each successful body return.
    pub acceptance: AcceptanceTest,
}

/// Randell recovery block: primary + alternates + acceptance test.
#[derive(Clone)]
pub struct RecoveryBlock {
    /// Logical name (telemetry unit).
    pub name: String,
    /// First attempt.
    pub primary: RecoveryBody,
    /// Ordered alternates.
    pub alternates: &'static [RecoveryBody],
    /// Acceptance test.
    pub acceptance: AcceptanceTest,
}

/// Outcome of [`run_recovery_block`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveryBlockReport {
    /// Zero-based index of the body that passed acceptance (`0` = primary).
    pub accepted_index: u32,
    /// How many bodies were attempted (including the accepted one).
    pub attempts: u32,
}

impl RecoveryBlock {
    /// Build a recovery block; rejects oversized alternate lists.
    pub fn new(params: RecoveryBlockParams) -> Result<Self> {
        if params.alternates.len() > MAX_RECOVERY_ALTERNATES {
            return Err(Error::InvalidArgument(format!(
                "at most {MAX_RECOVERY_ALTERNATES} recovery alternates"
            )));
        }
        Ok(Self {
            name: params.name,
            primary: params.primary,
            alternates: params.alternates,
            acceptance: params.acceptance,
        })
    }
}

/// Execute a recovery block until acceptance passes or all bodies fail.
pub fn run_recovery_block(block: &RecoveryBlock) -> Result<RecoveryBlockReport> {
    let total = block.alternates.len().saturating_add(1);
    let mut index = 0usize;
    let mut attempts = 0u32;
    while index < total {
        attempts = attempts.saturating_add(1);
        let body = if index == 0 {
            block.primary
        } else {
            let alt_index = index.saturating_sub(1);
            match block.alternates.get(alt_index) {
                Some(body) => *body,
                None => break,
            }
        };

        match body() {
            Ok(()) => match (block.acceptance)() {
                Ok(()) => {
                    return Ok(RecoveryBlockReport {
                        accepted_index: index as u32,
                        attempts,
                    });
                }
                Err(message) => {
                    let fault = Fault::reported(format!(
                        "recovery block '{}': acceptance rejected: {message}",
                        block.name
                    ));
                    record_fault(RecordFaultParams {
                        unit: block.name.as_str(),
                        fault: &fault,
                    });
                }
            },
            Err(message) => {
                let fault = Fault::reported(format!(
                    "recovery block '{}': body {index} failed: {message}",
                    block.name
                ));
                record_fault(RecordFaultParams {
                    unit: block.name.as_str(),
                    fault: &fault,
                });
            }
        }
        index = index.saturating_add(1);
    }

    Err(Error::BudgetExhausted {
        unit: block.name.clone(),
        detail: format!("recovery block exhausted after {attempts} attempt(s)"),
    })
}
