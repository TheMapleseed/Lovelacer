//! In-process supervisor behavior tests.
#![allow(missing_docs)]

use lovelacer::{Engine, RunOutcome, TerminalPolicy, register_unit};
use std::sync::atomic::{AtomicU32, Ordering};

#[test]
fn succeeds_without_restart() {
    fn ok_unit() -> Result<(), String> {
        Ok(())
    }
    register_unit("test_ok", ok_unit);

    let engine = Engine::builder()
        .in_process(true)
        .terminal(TerminalPolicy::ReturnError)
        .build()
        .unwrap();

    let outcome = engine.run_unit("test_ok").unwrap();
    assert_eq!(outcome, RunOutcome::Success { restarts: 0 });
}

#[test]
fn restarts_until_success() {
    static N: AtomicU32 = AtomicU32::new(0);
    fn flaky() -> Result<(), String> {
        if N.fetch_add(1, Ordering::SeqCst) < 2 {
            Err("boom".into())
        } else {
            Ok(())
        }
    }
    register_unit("test_flaky", flaky);

    let engine = Engine::builder()
        .in_process(true)
        .restart_budget(5)
        .terminal(TerminalPolicy::ReturnError)
        .backoff(std::time::Duration::ZERO)
        .build()
        .unwrap();

    let outcome = engine.run_unit("test_flaky").unwrap();
    assert_eq!(outcome, RunOutcome::Success { restarts: 2 });
}

#[test]
fn budget_exhausted_returns_error() {
    fn always_fail() -> Result<(), String> {
        Err("nope".into())
    }
    register_unit("test_fail", always_fail);

    let engine = Engine::builder()
        .in_process(true)
        .restart_budget(2)
        .terminal(TerminalPolicy::ReturnError)
        .backoff(std::time::Duration::ZERO)
        .build()
        .unwrap();

    let err = engine.run_unit("test_fail").unwrap_err();
    assert!(matches!(err, lovelacer::Error::BudgetExhausted { .. }));
}

#[test]
fn degrade_terminal_policy() {
    fn always_fail() -> Result<(), String> {
        Err("nope".into())
    }
    register_unit("test_degrade", always_fail);

    let engine = Engine::builder()
        .in_process(true)
        .restart_budget(1)
        .terminal(TerminalPolicy::Degrade)
        .backoff(std::time::Duration::ZERO)
        .build()
        .unwrap();

    match engine.run_unit("test_degrade").unwrap() {
        RunOutcome::Degraded { restarts, .. } => assert_eq!(restarts, 1),
        other => panic!("expected degraded, got {other:?}"),
    }
}
