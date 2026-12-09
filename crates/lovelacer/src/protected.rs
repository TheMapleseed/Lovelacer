//! Protected objects — mutual exclusion + entry barriers (Ada featureset C5).

use crate::error::{Error, Result};
use crate::fault::Fault;
use crate::fault_history::{RecordFaultParams, record_fault};
use std::sync::{Condvar, Mutex};
use std::time::Duration;

/// Maximum wait iterations for an entry barrier (Power of 10 bound).
pub const MAX_ENTRY_WAIT_ITERS: u32 = 10_000;

/// Shared protected state cell.
pub struct ProtectedObject<T> {
    name: String,
    inner: Mutex<T>,
    cvar: Condvar,
}

/// Parameters for [`ProtectedObject::new`].
pub struct ProtectedObjectParams<T> {
    /// Telemetry / diagnostics name.
    pub name: String,
    /// Initial protected value.
    pub initial: T,
}

/// Parameters for [`ProtectedObject::entry`].
pub struct EntryCallParams<G, B> {
    /// Entry barrier (Ada entry condition).
    pub guard: G,
    /// Body run under the lock once the guard holds.
    pub body: B,
    /// Per-iteration wait while the barrier is false.
    pub wait: Duration,
}

/// Parameters for [`ProtectedObject::timed_entry`] (Ada featureset C7).
pub struct TimedEntryParams<G, B> {
    /// Entry barrier.
    pub guard: G,
    /// Body run once the guard holds.
    pub body: B,
    /// Absolute deadline from now.
    pub timeout: Duration,
    /// Per-iteration wait slice (must be > 0).
    pub slice: Duration,
}

impl<T> ProtectedObject<T> {
    /// Create a protected object.
    pub fn new(params: ProtectedObjectParams<T>) -> Self {
        Self {
            name: params.name,
            inner: Mutex::new(params.initial),
            cvar: Condvar::new(),
        }
    }

    /// Borrow name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Run `body` under exclusive lock (Ada protected procedure).
    pub fn procedure<R>(&self, body: impl FnOnce(&mut T) -> R) -> Result<R> {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let out = body(&mut guard);
        self.cvar.notify_all();
        Ok(out)
    }

    /// Read-only call under lock (Ada protected function).
    pub fn function<R>(&self, body: impl FnOnce(&T) -> R) -> Result<R> {
        let guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        Ok(body(&guard))
    }

    /// Entry call: wait until `guard` holds, then run `body`.
    pub fn entry<G, B, R>(&self, params: EntryCallParams<G, B>) -> Result<R>
    where
        G: Fn(&T) -> bool,
        B: FnOnce(&mut T) -> R,
    {
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut iters = 0u32;
        while !(params.guard)(&guard) {
            if iters >= MAX_ENTRY_WAIT_ITERS {
                let fault = Fault::tasking_error(format!(
                    "protected '{}': entry barrier wait exhausted",
                    self.name
                ));
                record_fault(RecordFaultParams {
                    unit: self.name.as_str(),
                    fault: &fault,
                });
                return Err(Error::Internal(fault.to_string()));
            }
            let wait_result = self
                .cvar
                .wait_timeout(guard, params.wait)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard = wait_result.0;
            iters = iters.saturating_add(1);
        }
        let out = (params.body)(&mut guard);
        self.cvar.notify_all();
        Ok(out)
    }

    /// Timed entry call: like [`Self::entry`], but fails with
    /// [`FaultKind::TaskingError`](crate::fault::FaultKind::TaskingError) on timeout.
    pub fn timed_entry<G, B, R>(&self, params: TimedEntryParams<G, B>) -> Result<R>
    where
        G: Fn(&T) -> bool,
        B: FnOnce(&mut T) -> R,
    {
        if params.slice.is_zero() {
            return Err(Error::InvalidArgument(
                "timed_entry slice must be non-zero".into(),
            ));
        }
        let deadline = std::time::Instant::now() + params.timeout;
        let mut guard = self
            .inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut iters = 0u32;
        while !(params.guard)(&guard) {
            if iters >= MAX_ENTRY_WAIT_ITERS || std::time::Instant::now() >= deadline {
                let fault = Fault::tasking_error(format!(
                    "protected '{}': timed entry expired",
                    self.name
                ));
                record_fault(RecordFaultParams {
                    unit: self.name.as_str(),
                    fault: &fault,
                });
                return Err(Error::Internal(fault.to_string()));
            }
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            let slice = if remaining < params.slice {
                remaining
            } else {
                params.slice
            };
            if slice.is_zero() {
                let fault = Fault::tasking_error(format!(
                    "protected '{}': timed entry expired",
                    self.name
                ));
                record_fault(RecordFaultParams {
                    unit: self.name.as_str(),
                    fault: &fault,
                });
                return Err(Error::Internal(fault.to_string()));
            }
            let wait_result = self
                .cvar
                .wait_timeout(guard, slice)
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            guard = wait_result.0;
            iters = iters.saturating_add(1);
        }
        let out = (params.body)(&mut guard);
        self.cvar.notify_all();
        Ok(out)
    }
}
