//! Automated subprocess supervision tests using the fixture binary.
#![allow(missing_docs)]

use lovelacer::{Engine, RunOutcome, TerminalPolicy};
use std::path::PathBuf;
use std::time::Duration;

fn fixture_exe() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_lovelacer_subprocess_fixture"))
}

fn reset_counter(name: &str) {
    let path = std::env::temp_dir().join(format!("lovelacer_fixture_{name}"));
    let _ = std::fs::remove_file(path);
}

#[test]
fn subprocess_success() {
    reset_counter("always_ok");
    let engine = Engine::builder()
        .worker_exe(fixture_exe())
        .restart_budget(1)
        .terminal(TerminalPolicy::ReturnError)
        .backoff(Duration::ZERO)
        .build()
        .unwrap();
    let outcome = engine.run_unit("always_ok").unwrap();
    assert_eq!(outcome, RunOutcome::Success { restarts: 0 });
}

#[test]
fn subprocess_soft_fault_recovers() {
    reset_counter("fail_twice");
    let engine = Engine::builder()
        .worker_exe(fixture_exe())
        .restart_budget(5)
        .terminal(TerminalPolicy::ReturnError)
        .backoff(Duration::from_millis(5))
        .build()
        .unwrap();
    let outcome = engine.run_unit("fail_twice").unwrap();
    assert_eq!(outcome, RunOutcome::Success { restarts: 2 });
}

#[test]
fn subprocess_abort_recovers() {
    reset_counter("abort_once");
    let engine = Engine::builder()
        .worker_exe(fixture_exe())
        .restart_budget(3)
        .terminal(TerminalPolicy::ReturnError)
        .backoff(Duration::from_millis(5))
        .build()
        .unwrap();
    let outcome = engine.run_unit("abort_once").unwrap();
    assert_eq!(outcome, RunOutcome::Success { restarts: 1 });
}

#[test]
fn subprocess_hang_force_kill_recovers() {
    reset_counter("hang_once");
    let engine = Engine::builder()
        .worker_exe(fixture_exe())
        .restart_budget(2)
        .terminal(TerminalPolicy::ReturnError)
        .backoff(Duration::from_millis(5))
        .hang_timeout(Duration::from_millis(150))
        .kill_grace(Duration::from_millis(50))
        .build()
        .unwrap();
    let outcome = engine.run_unit("hang_once").unwrap();
    assert_eq!(outcome, RunOutcome::Success { restarts: 1 });
}
