//! Shared helpers for the Ada featureset rig.

#![allow(dead_code)]

use lovelacer::{Engine, TerminalPolicy};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

/// Serializes rig tests that touch process-global registries / statics.
static RIG_LOCK: Mutex<()> = Mutex::new(());

/// Hold while mutating global Lovelacer registries or shared test statics.
pub fn rig_guard() -> MutexGuard<'static, ()> {
    RIG_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Build an in-process engine with return-error terminal (safe for tests).
pub fn test_engine() -> Engine {
    match Engine::builder()
        .in_process(true)
        .terminal(TerminalPolicy::ReturnError)
        .backoff(Duration::ZERO)
        .restart_budget(3)
        .build()
    {
        Ok(engine) => engine,
        Err(err) => panic!("test engine: {err}"),
    }
}
