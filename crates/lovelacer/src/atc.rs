//! Abort / asynchronous transfer of control (Ada featureset C6).
//!
//! Rust cannot safely inject control into an arbitrary thread. This module
//! provides **cooperative ATC**: an abort token that supervised work polls.

use crate::error::{Error, Result};
use crate::fault::Fault;
use crate::fault_history::{RecordFaultParams, record_fault};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Shared abort flag for cooperative ATC.
#[derive(Debug, Clone)]
pub struct AbortToken {
    name: String,
    aborted: Arc<AtomicBool>,
}

/// Parameters for [`AbortToken::new`].
pub struct AbortTokenParams {
    /// Telemetry / diagnostics name.
    pub name: String,
}

impl AbortToken {
    /// Create a fresh (non-aborted) token.
    pub fn new(params: AbortTokenParams) -> Self {
        Self {
            name: params.name,
            aborted: Arc::new(AtomicBool::new(false)),
        }
    }

    /// Token name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Request abort (Ada ``abort T;`` style signal).
    pub fn request_abort(&self) {
        self.aborted.store(true, Ordering::SeqCst);
    }

    /// Clear abort (start of a new ATC region).
    pub fn clear(&self) {
        self.aborted.store(false, Ordering::SeqCst);
    }

    /// Whether abort has been requested.
    pub fn is_aborted(&self) -> bool {
        self.aborted.load(Ordering::SeqCst)
    }

    /// Poll abort; returns [`FaultKind::TaskingError`](crate::fault::FaultKind::TaskingError) if set.
    pub fn check(&self) -> Result<()> {
        if self.is_aborted() {
            let fault = Fault::tasking_error(format!("ATC abort on '{}'", self.name));
            record_fault(RecordFaultParams {
                unit: self.name.as_str(),
                fault: &fault,
            });
            return Err(Error::Internal(fault.to_string()));
        }
        Ok(())
    }
}

/// Parameters for [`run_until_abort_or_done`].
pub struct AtcRunParams<'a, F>
where
    F: FnMut(&AbortToken) -> Result<bool>,
{
    /// Abort token polled by `step`.
    pub token: &'a AbortToken,
    /// One step; return `Ok(true)` when finished, `Ok(false)` to continue.
    pub step: F,
    /// Maximum steps (Power of 10 bound).
    pub max_steps: u32,
    /// Optional deadline.
    pub timeout: Option<Duration>,
}

/// Report from an ATC-supervised run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AtcRunReport {
    /// Steps executed.
    pub steps: u32,
    /// Whether the body completed (`false` if aborted or timed out).
    pub completed: bool,
    /// Whether abort was observed.
    pub aborted: bool,
}

/// Run `step` until it reports done, abort is requested, steps/time expire.
pub fn run_until_abort_or_done<F>(mut params: AtcRunParams<'_, F>) -> Result<AtcRunReport>
where
    F: FnMut(&AbortToken) -> Result<bool>,
{
    if params.max_steps == 0 {
        return Err(Error::InvalidArgument(
            "ATC max_steps must be non-zero".into(),
        ));
    }
    let deadline = params.timeout.map(|d| Instant::now() + d);
    let mut steps = 0u32;
    while steps < params.max_steps {
        params.token.check()?;
        if let Some(deadline) = deadline {
            if Instant::now() >= deadline {
                let fault = Fault::tasking_error(format!(
                    "ATC timeout on '{}'",
                    params.token.name()
                ));
                record_fault(RecordFaultParams {
                    unit: params.token.name(),
                    fault: &fault,
                });
                return Err(Error::Internal(fault.to_string()));
            }
        }
        steps = steps.saturating_add(1);
        if (params.step)(params.token)? {
            return Ok(AtcRunReport {
                steps,
                completed: true,
                aborted: false,
            });
        }
    }
    Err(Error::BudgetExhausted {
        unit: params.token.name().to_string(),
        detail: format!("ATC max_steps {steps} exhausted"),
    })
}
