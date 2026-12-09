//! Shared stress helpers.

#![allow(dead_code)]

use lovelacer::{Engine, TerminalPolicy};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

/// Serializes tests that touch process-global registries / static counters.
static STRESS_LOCK: Mutex<()> = Mutex::new(());

/// Hold while mutating global Lovelacer state.
pub fn stress_guard() -> MutexGuard<'static, ()> {
    STRESS_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// In-process engine with return-error terminal (safe under CI).
pub fn stress_engine(budget: u32) -> Engine {
    Engine::builder()
        .in_process(true)
        .terminal(TerminalPolicy::ReturnError)
        .backoff(Duration::ZERO)
        .restart_budget(budget)
        .build()
        .expect("stress engine")
}

/// Default battery iteration count (keeps CI under a few seconds).
pub const BATTERY_ITERS: u32 = 256;

/// Parallel worker count for contention tests.
pub const WORKERS: usize = 8;

/// Per-worker inner loops for contention tests.
pub const WORKER_ITERS: u32 = 64;
