//! In-process supervised tasks (Ada featureset C4).

use crate::error::{Error, Result};
use crate::fault::Fault;
use crate::fault_history::{RecordFaultParams, record_fault};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

/// Maximum restarts for a supervised task.
pub const MAX_TASK_RESTARTS: u32 = 64;

/// Task body — `Ok(())` means clean completion.
pub type TaskBody = fn() -> std::result::Result<(), String>;

/// Parameters for [`run_supervised_task`].
pub struct SupervisedTaskParams {
    /// Telemetry name.
    pub name: String,
    /// Body executed in a dedicated thread.
    pub body: TaskBody,
    /// How many restarts after the first attempt.
    pub restart_budget: u32,
    /// Backoff between restarts.
    pub backoff: Duration,
}

/// Report from a supervised task run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SupervisedTaskReport {
    /// Restarts performed before success.
    pub restarts: u32,
}

/// Run `body` in a worker thread; restart on failure until budget exhausted.
pub fn run_supervised_task(params: SupervisedTaskParams) -> Result<SupervisedTaskReport> {
    if params.restart_budget > MAX_TASK_RESTARTS {
        return Err(Error::InvalidArgument(format!(
            "restart_budget exceeds {MAX_TASK_RESTARTS}"
        )));
    }
    let max_attempts = params.restart_budget.saturating_add(1);
    let mut attempt = 0u32;
    let mut restarts = 0u32;
    while attempt < max_attempts {
        attempt = attempt.saturating_add(1);
        let (tx, rx) = mpsc::channel();
        let body = params.body;
        let handle = thread::spawn(move || {
            let outcome = body();
            let _ = tx.send(outcome);
        });
        let join_err = handle.join().err();
        let outcome = match rx.recv() {
            Ok(outcome) => outcome,
            Err(_) => Err("supervised task channel closed".into()),
        };
        if let Some(_panic) = join_err {
            let fault = Fault::tasking_error(format!(
                "supervised task '{}': worker panicked",
                params.name
            ));
            record_fault(RecordFaultParams {
                unit: params.name.as_str(),
                fault: &fault,
            });
            if attempt < max_attempts {
                restarts = restarts.saturating_add(1);
                if !params.backoff.is_zero() {
                    thread::sleep(params.backoff);
                }
                continue;
            }
            return Err(Error::BudgetExhausted {
                unit: params.name,
                detail: fault.to_string(),
            });
        }
        match outcome {
            Ok(()) => {
                return Ok(SupervisedTaskReport { restarts });
            }
            Err(message) => {
                let fault = Fault::tasking_error(format!(
                    "supervised task '{}': {message}",
                    params.name
                ));
                record_fault(RecordFaultParams {
                    unit: params.name.as_str(),
                    fault: &fault,
                });
                if attempt < max_attempts {
                    restarts = restarts.saturating_add(1);
                    if !params.backoff.is_zero() {
                        thread::sleep(params.backoff);
                    }
                    continue;
                }
                return Err(Error::BudgetExhausted {
                    unit: params.name,
                    detail: fault.to_string(),
                });
            }
        }
    }
    Err(Error::Internal(
        "supervised task loop exited without outcome".into(),
    ))
}
