//! Shared helpers for the Ada featureset rig.

#![allow(dead_code)]

use lovelacer::{Engine, TerminalPolicy};
use std::time::Duration;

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
