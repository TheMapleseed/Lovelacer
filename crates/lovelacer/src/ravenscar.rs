//! Ravenscar-profile subset (Ada featureset C8).
//!
//! Enforces a static tasking profile suitable for high-integrity hosts:
//! fixed task slots, freeze-after-elaboration, no abort, no dynamic spawn.

use crate::error::{Error, Result};
use crate::fault::Fault;
use crate::fault_history::{RecordFaultParams, record_fault};
use crate::supervised_task::{SupervisedTaskParams, SupervisedTaskReport, run_supervised_task};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

/// Maximum static task slots in a Ravenscar set.
pub const MAX_RAVENSCAR_TASKS: usize = 16;

/// Ravenscar profile constraints.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RavenscarProfile {
    /// Maximum task slots.
    pub max_tasks: usize,
    /// When true, further registration is rejected.
    pub frozen: bool,
    /// Abort / ATC is forbidden under this profile.
    pub allow_abort: bool,
}

impl Default for RavenscarProfile {
    fn default() -> Self {
        Self {
            max_tasks: MAX_RAVENSCAR_TASKS,
            frozen: false,
            allow_abort: false,
        }
    }
}

/// One static task slot.
#[derive(Clone)]
pub struct RavenscarTask {
    /// Task name.
    pub name: String,
    /// Body.
    pub body: fn() -> std::result::Result<(), String>,
    /// Restart budget for supervised runs.
    pub restart_budget: u32,
}

/// Static task set under Ravenscar constraints.
pub struct RavenscarSet {
    profile: RavenscarProfile,
    tasks: Vec<RavenscarTask>,
    frozen: AtomicBool,
}

/// Parameters for [`RavenscarSet::new`].
pub struct RavenscarSetParams {
    /// Profile constraints.
    pub profile: RavenscarProfile,
}

impl RavenscarSet {
    /// Create an empty set.
    pub fn new(params: RavenscarSetParams) -> Result<Self> {
        if params.profile.max_tasks == 0 || params.profile.max_tasks > MAX_RAVENSCAR_TASKS {
            return Err(Error::InvalidArgument(format!(
                "Ravenscar max_tasks must be 1..={MAX_RAVENSCAR_TASKS}"
            )));
        }
        if params.profile.allow_abort {
            return Err(Error::InvalidArgument(
                "Ravenscar subset forbids abort/ATC (allow_abort must be false)".into(),
            ));
        }
        Ok(Self {
            profile: params.profile,
            tasks: Vec::with_capacity(params.profile.max_tasks),
            frozen: AtomicBool::new(params.profile.frozen),
        })
    }

    /// Borrow profile.
    pub fn profile(&self) -> RavenscarProfile {
        let mut profile = self.profile;
        profile.frozen = self.frozen.load(Ordering::SeqCst);
        profile
    }

    /// Register a static task during elaboration.
    pub fn register(&mut self, task: RavenscarTask) -> Result<()> {
        if self.frozen.load(Ordering::SeqCst) {
            let fault = Fault::program_error("Ravenscar: register after freeze");
            record_fault(RecordFaultParams {
                unit: task.name.as_str(),
                fault: &fault,
            });
            return Err(Error::Internal(fault.to_string()));
        }
        if self.tasks.len() >= self.profile.max_tasks {
            return Err(Error::InvalidArgument(format!(
                "Ravenscar: at most {} tasks",
                self.profile.max_tasks
            )));
        }
        self.tasks.push(task);
        Ok(())
    }

    /// Freeze the set (end of elaboration).
    pub fn freeze(&self) {
        self.frozen.store(true, Ordering::SeqCst);
    }

    /// Number of registered tasks.
    pub fn len(&self) -> usize {
        self.tasks.len()
    }

    /// Whether no tasks are registered.
    pub fn is_empty(&self) -> bool {
        self.tasks.is_empty()
    }

    /// Run every static task once under the supervised-task runner.
    pub fn run_all(&self) -> Result<Vec<SupervisedTaskReport>> {
        if !self.frozen.load(Ordering::SeqCst) {
            return Err(Error::InvalidArgument(
                "Ravenscar: freeze() before run_all".into(),
            ));
        }
        let mut out = Vec::with_capacity(self.tasks.len());
        let mut index = 0usize;
        while index < self.tasks.len() {
            let Some(task) = self.tasks.get(index) else {
                break;
            };
            let report = run_supervised_task(SupervisedTaskParams {
                name: task.name.clone(),
                body: task.body,
                restart_budget: task.restart_budget,
                backoff: Duration::ZERO,
            })?;
            out.push(report);
            index = index.saturating_add(1);
        }
        Ok(out)
    }
}
