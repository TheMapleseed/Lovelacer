//! C1–C3 active (process-level); C4–C8 ignored scaffolds.

use lovelacer::{Engine, RestartWindowParams, RunOutcome, TerminalPolicy, register_unit};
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
#[ignore = "Ada featureset C6: abort/ATC not implemented"]
fn c6_abort_atc() {
    panic!("implement abort / ATC");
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
#[ignore = "Ada featureset C8: Ravenscar subset not implemented"]
fn c8_ravenscar_subset() {
    panic!("implement Ravenscar profile subset");
}
