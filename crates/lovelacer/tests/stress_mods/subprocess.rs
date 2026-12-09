//! Real subprocess-supervisor battering via the fixture binary.

use lovelacer::{Engine, RunOutcome, TerminalPolicy};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use crate::common::stress_guard;

fn fixture_exe() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_lovelacer_subprocess_fixture"))
}

fn reset_counter(name: &str) {
    let path = std::env::temp_dir().join(format!("lovelacer_fixture_{name}"));
    let _ = std::fs::remove_file(path);
}

#[test]
fn stress_subprocess_soft_fault_storm() {
    let _g = stress_guard();
    let engine = Engine::builder()
        .worker_exe(fixture_exe())
        .restart_budget(5)
        .terminal(TerminalPolicy::ReturnError)
        .backoff(Duration::from_millis(1))
        .build()
        .unwrap();

    let start = Instant::now();
    let mut cycle = 0u32;
    while cycle < 32 {
        reset_counter("fail_twice");
        assert_eq!(
            engine.run_unit("fail_twice").unwrap(),
            RunOutcome::Success { restarts: 2 },
            "subprocess soft-fault cycle {cycle}"
        );
        cycle = cycle.saturating_add(1);
    }
    println!(
        "stress_subprocess_soft_fault_storm: 32 cycles in {:?}",
        start.elapsed()
    );
}

#[test]
fn stress_subprocess_abort_recover_storm() {
    let _g = stress_guard();
    let engine = Engine::builder()
        .worker_exe(fixture_exe())
        .restart_budget(3)
        .terminal(TerminalPolicy::ReturnError)
        .backoff(Duration::from_millis(1))
        .build()
        .unwrap();

    let start = Instant::now();
    let mut cycle = 0u32;
    while cycle < 16 {
        reset_counter("abort_once");
        assert_eq!(
            engine.run_unit("abort_once").unwrap(),
            RunOutcome::Success { restarts: 1 },
            "subprocess abort cycle {cycle}"
        );
        cycle = cycle.saturating_add(1);
    }
    println!(
        "stress_subprocess_abort_recover_storm: 16 cycles in {:?}",
        start.elapsed()
    );
}

#[test]
fn stress_subprocess_success_burst() {
    let _g = stress_guard();
    reset_counter("always_ok");
    let engine = Engine::builder()
        .worker_exe(fixture_exe())
        .restart_budget(1)
        .terminal(TerminalPolicy::ReturnError)
        .backoff(Duration::ZERO)
        .build()
        .unwrap();

    let mut cycle = 0u32;
    while cycle < 64 {
        assert_eq!(
            engine.run_unit("always_ok").unwrap(),
            RunOutcome::Success { restarts: 0 }
        );
        cycle = cycle.saturating_add(1);
    }
}
