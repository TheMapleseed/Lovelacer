//! Long soak tests — ignored by default; run with ``--ignored``.

use lovelacer::{
    Engine, EntryCallParams, ProtectedObject, ProtectedObjectParams, RunOutcome, TerminalPolicy,
    clear_fault_history, fault_history_len, register_unit,
};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use crate::common::stress_guard;

/// Extended soak iteration count (opt-in via ``--ignored``).
const SOAK_ITERS: u32 = 50_000;

#[test]
#[ignore = "soak: long restart storm — run with --ignored"]
fn soak_restart_storm() {
    let _g = stress_guard();
    clear_fault_history();
    static N: AtomicU32 = AtomicU32::new(0);
    N.store(0, Ordering::SeqCst);

    fn flaky() -> Result<(), String> {
        let n = N.fetch_add(1, Ordering::SeqCst);
        if n % 2 == 0 {
            Err("soak".into())
        } else {
            Ok(())
        }
    }
    register_unit("soak_storm", flaky);
    let engine = Engine::builder()
        .in_process(true)
        .terminal(TerminalPolicy::ReturnError)
        .backoff(Duration::ZERO)
        .restart_budget(3)
        .build()
        .unwrap();

    let start = Instant::now();
    let mut cycle = 0u32;
    while cycle < SOAK_ITERS {
        assert_eq!(
            engine.run_unit("soak_storm").unwrap(),
            RunOutcome::Success { restarts: 1 }
        );
        cycle = cycle.saturating_add(1);
    }
    println!(
        "soak_restart_storm: {} cycles in {:?}",
        SOAK_ITERS,
        start.elapsed()
    );
    assert!(fault_history_len() > 0);
}

#[test]
#[ignore = "soak: protected-object contention — run with --ignored"]
fn soak_protected_object_contention() {
    let obj = Arc::new(ProtectedObject::new(ProtectedObjectParams {
        name: "soak_po".into(),
        initial: 0u64,
    }));
    let workers = 32usize;
    let iters = 10_000u32;
    let mut handles = Vec::with_capacity(workers);
    let mut w = 0usize;
    let start = Instant::now();
    while w < workers {
        let obj = Arc::clone(&obj);
        handles.push(thread::spawn(move || {
            let mut i = 0u32;
            while i < iters {
                obj.procedure(|n: &mut u64| {
                    *n = n.saturating_add(1);
                })
                .unwrap();
                i = i.saturating_add(1);
            }
        }));
        w = w.saturating_add(1);
    }
    for handle in handles {
        handle.join().unwrap();
    }
    let total = obj.function(|n: &u64| *n).unwrap();
    assert_eq!(total, (workers as u64).saturating_mul(u64::from(iters)));
    println!(
        "soak_protected_object_contention: total={total} in {:?}",
        start.elapsed()
    );
}

#[test]
#[ignore = "soak: barrier entry chatter — run with --ignored"]
fn soak_entry_barrier_chatter() {
    let obj = Arc::new(ProtectedObject::new(ProtectedObjectParams {
        name: "soak_entry".into(),
        initial: 0u32,
    }));
    let start = Instant::now();
    let mut round = 0u32;
    while round < 2_000 {
        obj.procedure(|n: &mut u32| {
            *n = 0;
        })
        .unwrap();
        let consumer = {
            let obj = Arc::clone(&obj);
            thread::spawn(move || {
                obj.entry(EntryCallParams {
                    guard: |n: &u32| *n == 1,
                    body: |n: &mut u32| *n,
                    wait: Duration::from_millis(1),
                })
                .unwrap()
            })
        };
        obj.procedure(|n: &mut u32| {
            *n = 1;
        })
        .unwrap();
        assert_eq!(consumer.join().unwrap(), 1);
        round = round.saturating_add(1);
    }
    println!(
        "soak_entry_barrier_chatter: 2000 rounds in {:?}",
        start.elapsed()
    );
}

#[test]
#[ignore = "soak: subprocess soft-fault storm — run with --ignored"]
fn soak_subprocess_soft_fault() {
    use lovelacer::{Engine, RunOutcome, TerminalPolicy};
    use std::path::PathBuf;

    let _g = stress_guard();
    let fixture = PathBuf::from(env!("CARGO_BIN_EXE_lovelacer_subprocess_fixture"));
    let engine = Engine::builder()
        .worker_exe(fixture)
        .restart_budget(5)
        .terminal(TerminalPolicy::ReturnError)
        .backoff(Duration::from_millis(1))
        .build()
        .unwrap();

    let start = Instant::now();
    let mut cycle = 0u32;
    while cycle < 128 {
        let path = std::env::temp_dir().join("lovelacer_fixture_fail_twice");
        let _ = std::fs::remove_file(path);
        assert_eq!(
            engine.run_unit("fail_twice").unwrap(),
            RunOutcome::Success { restarts: 2 }
        );
        cycle = cycle.saturating_add(1);
    }
    println!(
        "soak_subprocess_soft_fault: 128 cycles in {:?}",
        start.elapsed()
    );
}
