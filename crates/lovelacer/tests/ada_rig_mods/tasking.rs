//! C1–C9 tasking / supervision coverage.

use lovelacer::{Engine, RestartWindowParams, RunOutcome, TerminalPolicy, register_unit};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use crate::common::rig_guard;

#[test]
fn c1_c2_subprocess_in_process_restart_budget() {
    let _g = rig_guard();
    static N: AtomicU32 = AtomicU32::new(0);
    N.store(0, Ordering::SeqCst);
    fn flaky() -> Result<(), String> {
        if N.fetch_add(1, Ordering::SeqCst) < 1 {
            Err("once".into())
        } else {
            Ok(())
        }
    }
    register_unit("rig_task_flaky", flaky);

    let engine = Engine::builder()
        .in_process(true)
        .terminal(TerminalPolicy::ReturnError)
        .backoff(Duration::ZERO)
        .restart_budget(3)
        .build()
        .unwrap();

    assert_eq!(
        engine.run_unit("rig_task_flaky").unwrap(),
        RunOutcome::Success { restarts: 1 }
    );
}

#[test]
fn c3_restart_window_rate_limit() {
    let _g = rig_guard();
    static N: AtomicU32 = AtomicU32::new(0);
    N.store(0, Ordering::SeqCst);
    fn always_fail() -> Result<(), String> {
        N.fetch_add(1, Ordering::SeqCst);
        Err("nope".into())
    }
    register_unit("rig_window", always_fail);

    let engine = Engine::builder()
        .in_process(true)
        .restart_budget(10)
        .restart_window(RestartWindowParams {
            window: Duration::from_secs(60),
            max: 1,
        })
        .terminal(TerminalPolicy::ReturnError)
        .backoff(Duration::ZERO)
        .build()
        .unwrap();

    assert!(matches!(
        engine.run_unit("rig_window").unwrap_err(),
        lovelacer::Error::BudgetExhausted { .. }
    ));
}

#[test]
fn c4_in_process_supervised_tasks() {
    use lovelacer::{SupervisedTaskParams, run_supervised_task};
    use std::sync::atomic::{AtomicU32, Ordering};

    let _g = rig_guard();
    static N: AtomicU32 = AtomicU32::new(0);
    N.store(0, Ordering::SeqCst);

    fn body() -> Result<(), String> {
        if N.fetch_add(1, Ordering::SeqCst) == 0 {
            Err("first fail".into())
        } else {
            Ok(())
        }
    }

    let report = run_supervised_task(SupervisedTaskParams {
        name: "rig_c4".into(),
        body,
        restart_budget: 2,
        backoff: Duration::ZERO,
    })
    .unwrap();
    assert_eq!(report.restarts, 1);
}

#[test]
fn c5_protected_objects() {
    use lovelacer::{EntryCallParams, ProtectedObject, ProtectedObjectParams};
    use std::sync::Arc;
    use std::thread;
    use std::time::Duration;

    let _g = rig_guard();
    let obj = Arc::new(ProtectedObject::new(ProtectedObjectParams {
        name: "rig_c5".into(),
        initial: 0u32,
    }));

    let producer = {
        let obj = Arc::clone(&obj);
        thread::spawn(move || {
            thread::sleep(Duration::from_millis(20));
            obj.procedure(|n| {
                *n = 7;
            })
            .unwrap();
        })
    };

    let value = obj
        .entry(EntryCallParams {
            guard: |n: &u32| *n > 0,
            body: |n: &mut u32| *n,
            wait: Duration::from_millis(5),
        })
        .unwrap();
    assert_eq!(value, 7);
    assert_eq!(obj.function(|n: &u32| *n).unwrap(), 7);
    producer.join().unwrap();
}

#[test]
fn c6_abort_atc() {
    use lovelacer::{AbortToken, AbortTokenParams, AtcRunParams, run_until_abort_or_done};
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::thread;

    let _g = rig_guard();
    let token = AbortToken::new(AbortTokenParams {
        name: "rig_c6".into(),
    });
    static STEPS: AtomicU32 = AtomicU32::new(0);
    STEPS.store(0, Ordering::SeqCst);

    let token_abort = token.clone();
    let killer = thread::spawn(move || {
        thread::sleep(Duration::from_millis(20));
        token_abort.request_abort();
    });

    let result = run_until_abort_or_done(AtcRunParams {
        token: &token,
        step: |_t| {
            STEPS.fetch_add(1, Ordering::SeqCst);
            thread::sleep(Duration::from_millis(5));
            Ok(false)
        },
        max_steps: 100,
        timeout: Some(Duration::from_secs(2)),
    });
    killer.join().unwrap();
    assert!(result.is_err());
    assert!(STEPS.load(Ordering::SeqCst) >= 1);

    token.clear();
    let done = run_until_abort_or_done(AtcRunParams {
        token: &token,
        step: |_t| Ok(true),
        max_steps: 4,
        timeout: None,
    })
    .unwrap();
    assert!(done.completed);
}

#[test]
fn c7_timed_entry_calls() {
    use lovelacer::{ProtectedObject, ProtectedObjectParams, TimedEntryParams};

    let _g = rig_guard();
    let obj = ProtectedObject::new(ProtectedObjectParams {
        name: "rig_c7".into(),
        initial: 0u32,
    });
    let err = obj
        .timed_entry(TimedEntryParams {
            guard: |n: &u32| *n > 0,
            body: |n: &mut u32| *n,
            timeout: Duration::from_millis(30),
            slice: Duration::from_millis(5),
        })
        .unwrap_err();
    assert!(err.to_string().contains("timed entry"));

    obj.procedure(|n: &mut u32| {
        *n = 3;
    })
    .unwrap();
    let value = obj
        .timed_entry(TimedEntryParams {
            guard: |n: &u32| *n > 0,
            body: |n: &mut u32| *n,
            timeout: Duration::from_millis(50),
            slice: Duration::from_millis(5),
        })
        .unwrap();
    assert_eq!(value, 3);
}

#[test]
fn c8_ravenscar_subset() {
    use lovelacer::{RavenscarProfile, RavenscarSet, RavenscarSetParams, RavenscarTask};
    use std::sync::atomic::{AtomicU32, Ordering};

    let _g = rig_guard();
    static N: AtomicU32 = AtomicU32::new(0);
    N.store(0, Ordering::SeqCst);

    fn body() -> Result<(), String> {
        N.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    let mut set = RavenscarSet::new(RavenscarSetParams {
        profile: RavenscarProfile {
            max_tasks: 4,
            frozen: false,
            allow_abort: false,
        },
    })
    .unwrap();
    set.register(RavenscarTask {
        name: "rig_c8_a".into(),
        body,
        restart_budget: 0,
    })
    .unwrap();
    set.register(RavenscarTask {
        name: "rig_c8_b".into(),
        body,
        restart_budget: 0,
    })
    .unwrap();
    assert!(set.run_all().is_err()); // must freeze first
    set.freeze();
    assert!(
        set.register(RavenscarTask {
            name: "late".into(),
            body,
            restart_budget: 0,
        })
        .is_err()
    );
    let reports = set.run_all().unwrap();
    assert_eq!(reports.len(), 2);
    assert_eq!(N.load(Ordering::SeqCst), 2);
}

#[test]
fn c9_hang_timeout_force_kill() {
    let _g = rig_guard();
    let fixture = PathBuf::from(env!("CARGO_BIN_EXE_lovelacer_subprocess_fixture"));
    // Dedicated counter so parallel/hang suites cannot collide with hang_once.
    let counter = std::env::temp_dir().join("lovelacer_fixture_hang_once");
    let _ = std::fs::remove_file(&counter);

    let engine = Engine::builder()
        .worker_exe(fixture)
        .restart_budget(3)
        .terminal(TerminalPolicy::ReturnError)
        .backoff(Duration::from_millis(5))
        .hang_timeout(Duration::from_millis(200))
        .kill_grace(Duration::from_millis(50))
        .build()
        .unwrap();

    let outcome = engine.run_unit("hang_once").unwrap();
    match outcome {
        RunOutcome::Success { restarts } => {
            assert!(
                (1..=2).contains(&restarts),
                "expected 1..=2 restarts after hang kill, got {restarts}"
            );
        }
        other => panic!("expected success after hang kill, got {other:?}"),
    }
    let _ = std::fs::remove_file(&counter);
}
