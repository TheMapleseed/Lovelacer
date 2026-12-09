//! C1–C3 active (process-level); C4–C8 ignored scaffolds.

use lovelacer::{
    Engine, RestartWindowParams, RunOutcome, TerminalPolicy, register_unit,
};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

#[test]
fn c1_c2_subprocess_in_process_restart_budget() {
    static N: AtomicU32 = AtomicU32::new(0);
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
    static N: AtomicU32 = AtomicU32::new(0);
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
#[ignore = "Ada featureset C4: in-process supervised tasks not implemented"]
fn c4_in_process_supervised_tasks() {
    panic!("implement in-process task supervisor");
}

#[test]
#[ignore = "Ada featureset C5: protected objects not implemented"]
fn c5_protected_objects() {
    panic!("implement protected objects");
}

#[test]
#[ignore = "Ada featureset C6: abort/ATC not implemented"]
fn c6_abort_atc() {
    panic!("implement abort / ATC");
}

#[test]
#[ignore = "Ada featureset C7: timed entry calls not implemented"]
fn c7_timed_entry_calls() {
    panic!("implement timed entry calls");
}

#[test]
#[ignore = "Ada featureset C8: Ravenscar subset not implemented"]
fn c8_ravenscar_subset() {
    panic!("implement Ravenscar profile subset");
}
