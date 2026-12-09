//! Concurrency battering: protected objects, timed entry, supervised tasks,
//! modes, quantified/constrained, contract values.

use lovelacer::{
    Controlled, ControlledBox, EntryCallParams, ModeRequest, OldI64Params, OldValues,
    ProtectedObject, ProtectedObjectParams, QuantifiedParams, RangeI64, RangeI64Params,
    Result as LovResult, ResultValue, ScopeGuard, SupervisedTaskParams, SystemMode,
    TimedEntryParams, clear_contract_values, clear_fault_history, current_mode, exists, for_all,
    get_old_values, get_result_value, request_mode, reset_mode, run_supervised_task,
    set_old_values, set_result_value,
};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::thread;
use std::time::Duration;

use crate::common::{WORKER_ITERS, WORKERS, stress_guard};

#[test]
fn stress_protected_object_contention() {
    let obj = Arc::new(ProtectedObject::new(ProtectedObjectParams {
        name: "stress_po".into(),
        initial: 0u64,
    }));

    let mut handles = Vec::with_capacity(WORKERS);
    let mut worker = 0usize;
    while worker < WORKERS {
        let obj = Arc::clone(&obj);
        handles.push(thread::spawn(move || {
            let mut i = 0u32;
            while i < WORKER_ITERS {
                obj.procedure(|n: &mut u64| {
                    *n = n.saturating_add(1);
                })
                .unwrap();
                i = i.saturating_add(1);
            }
        }));
        worker = worker.saturating_add(1);
    }
    for handle in handles {
        handle.join().unwrap();
    }
    let total = obj.function(|n: &u64| *n).unwrap();
    assert_eq!(total, (WORKERS as u64).saturating_mul(WORKER_ITERS as u64));
}

#[test]
fn stress_timed_entry_timeout_and_success() {
    let obj = Arc::new(ProtectedObject::new(ProtectedObjectParams {
        name: "stress_te".into(),
        initial: 0u32,
    }));

    // Timeout path under contention of waiters.
    let mut waiters = Vec::new();
    let mut w = 0usize;
    while w < 4 {
        let obj = Arc::clone(&obj);
        waiters.push(thread::spawn(move || {
            obj.timed_entry(TimedEntryParams {
                guard: |n: &u32| *n > 1000,
                body: |n: &mut u32| *n,
                timeout: Duration::from_millis(40),
                slice: Duration::from_millis(5),
            })
        }));
        w = w.saturating_add(1);
    }
    for handle in waiters {
        assert!(handle.join().unwrap().is_err());
    }

    // Success path: producer unlocks barrier.
    let consumer = {
        let obj = Arc::clone(&obj);
        thread::spawn(move || {
            obj.entry(EntryCallParams {
                guard: |n: &u32| *n == 7,
                body: |n: &mut u32| *n,
                wait: Duration::from_millis(5),
            })
        })
    };
    thread::sleep(Duration::from_millis(15));
    obj.procedure(|n: &mut u32| {
        *n = 7;
    })
    .unwrap();
    assert_eq!(consumer.join().unwrap().unwrap(), 7);
}

#[test]
fn stress_supervised_tasks_parallel_slots() {
    let _g = stress_guard();
    clear_fault_history();

    static S0: AtomicU32 = AtomicU32::new(0);
    static S1: AtomicU32 = AtomicU32::new(0);
    static S2: AtomicU32 = AtomicU32::new(0);
    static S3: AtomicU32 = AtomicU32::new(0);
    S0.store(0, Ordering::SeqCst);
    S1.store(0, Ordering::SeqCst);
    S2.store(0, Ordering::SeqCst);
    S3.store(0, Ordering::SeqCst);

    fn b0() -> Result<(), String> {
        if S0.fetch_add(1, Ordering::SeqCst) == 0 {
            Err("s0".into())
        } else {
            Ok(())
        }
    }
    fn b1() -> Result<(), String> {
        if S1.fetch_add(1, Ordering::SeqCst) == 0 {
            Err("s1".into())
        } else {
            Ok(())
        }
    }
    fn b2() -> Result<(), String> {
        if S2.fetch_add(1, Ordering::SeqCst) == 0 {
            Err("s2".into())
        } else {
            Ok(())
        }
    }
    fn b3() -> Result<(), String> {
        if S3.fetch_add(1, Ordering::SeqCst) == 0 {
            Err("s3".into())
        } else {
            Ok(())
        }
    }

    let bodies = [b0, b1, b2, b3];
    let mut handles = Vec::new();
    let mut idx = 0usize;
    while idx < bodies.len() {
        let body = bodies[idx];
        let name = format!("stress_sup_{idx}");
        handles.push(thread::spawn(move || {
            let mut cycle = 0u32;
            while cycle < 32 {
                // Reset corresponding counter by re-running until success with fresh fail.
                // Each call path uses its own static; re-arm by storing 0 before run.
                match idx {
                    0 => S0.store(0, Ordering::SeqCst),
                    1 => S1.store(0, Ordering::SeqCst),
                    2 => S2.store(0, Ordering::SeqCst),
                    _ => S3.store(0, Ordering::SeqCst),
                }
                let report = run_supervised_task(SupervisedTaskParams {
                    name: name.clone(),
                    body,
                    restart_budget: 2,
                    backoff: Duration::ZERO,
                })
                .unwrap();
                assert_eq!(report.restarts, 1);
                cycle = cycle.saturating_add(1);
            }
        }));
        idx = idx.saturating_add(1);
    }
    for handle in handles {
        handle.join().unwrap();
    }
}

#[test]
fn stress_mode_transitions_serialized() {
    let _g = stress_guard();
    let mut cycle = 0u32;
    while cycle < 128 {
        reset_mode(lovelacer::MODE_RESET_CONFIRM).expect("reset");
        assert_eq!(current_mode(), SystemMode::Nominal);
        request_mode(ModeRequest {
            mode: SystemMode::Degraded,
            allow_upgrade: false,
        })
        .unwrap();
        request_mode(ModeRequest {
            mode: SystemMode::Safe,
            allow_upgrade: false,
        })
        .unwrap();
        assert!(
            request_mode(ModeRequest {
                mode: SystemMode::Nominal,
                allow_upgrade: false,
            })
            .is_err()
        );
        request_mode(ModeRequest {
            mode: SystemMode::Nominal,
            allow_upgrade: true,
        })
        .unwrap();
        cycle = cycle.saturating_add(1);
    }
    reset_mode(lovelacer::MODE_RESET_CONFIRM).expect("reset");
}

#[test]
fn stress_scope_guard_lifo_stack() {
    static ORDER: AtomicU64 = AtomicU64::new(0);
    let mut cycle = 0u32;
    while cycle < 128 {
        ORDER.store(0, Ordering::SeqCst);
        {
            let _a = ScopeGuard::new(|| {
                ORDER.fetch_add(100, Ordering::SeqCst);
            });
            let _b = ScopeGuard::new(|| {
                ORDER.fetch_add(10, Ordering::SeqCst);
            });
            let _c = ScopeGuard::new(|| {
                ORDER.fetch_add(1, Ordering::SeqCst);
            });
        }
        assert_eq!(ORDER.load(Ordering::SeqCst), 111);
        cycle = cycle.saturating_add(1);
    }
}

#[test]
fn stress_controlled_lifecycle_churn() {
    static INIT: AtomicU32 = AtomicU32::new(0);
    static ADJ: AtomicU32 = AtomicU32::new(0);
    static FIN: AtomicU32 = AtomicU32::new(0);
    INIT.store(0, Ordering::SeqCst);
    ADJ.store(0, Ordering::SeqCst);
    FIN.store(0, Ordering::SeqCst);

    #[derive(Clone)]
    struct Sample {
        n: u32,
    }
    impl Controlled for Sample {
        fn initialize(&mut self) -> LovResult<()> {
            INIT.fetch_add(1, Ordering::SeqCst);
            self.n = self.n.saturating_add(1);
            Ok(())
        }
        fn adjust(&mut self) -> LovResult<()> {
            ADJ.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
        fn finalize(&mut self) -> LovResult<()> {
            FIN.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    }

    let mut cycle = 0u32;
    while cycle < 64 {
        let boxed = ControlledBox::new(Sample { n: 0 }).unwrap();
        let clone = boxed.adjusted_clone().unwrap();
        clone.finalize_now().unwrap();
        drop(boxed);
        cycle = cycle.saturating_add(1);
    }
    assert_eq!(INIT.load(Ordering::SeqCst), 64);
    assert_eq!(ADJ.load(Ordering::SeqCst), 64);
    assert_eq!(FIN.load(Ordering::SeqCst), 128);
}

#[test]
fn stress_quantified_and_ranges() {
    let mut buf = Vec::with_capacity(512);
    let mut i = 0i64;
    while i < 512 {
        buf.push(i);
        i = i.saturating_add(1);
    }
    let mut cycle = 0u32;
    while cycle < 64 {
        for_all(QuantifiedParams {
            items: &buf,
            pred: |n| *n >= 0,
        })
        .unwrap();
        exists(QuantifiedParams {
            items: &buf,
            pred: |n| *n == 250,
        })
        .unwrap();
        let range = RangeI64::new(RangeI64Params { min: 0, max: 511 });
        assert_eq!(range.check(250).unwrap(), 250);
        assert!(range.check(999).is_err());
        cycle = cycle.saturating_add(1);
    }
}

#[test]
fn stress_contract_values_churn() {
    let _g = stress_guard();
    clear_contract_values();
    let mut cycle = 0u32;
    while cycle < 128 {
        let mut old = OldValues::new();
        old.set_i64(OldI64Params {
            name: "x".into(),
            value: i64::from(cycle),
        })
        .unwrap();
        set_old_values("stress_cv", old);
        let mut result = ResultValue::new();
        result.set_i64(i64::from(cycle).saturating_add(1));
        set_result_value("stress_cv", result);
        assert_eq!(
            get_old_values("stress_cv").unwrap().get_i64("x"),
            Some(i64::from(cycle))
        );
        assert_eq!(
            get_result_value("stress_cv").unwrap().get_i64(),
            Some(i64::from(cycle).saturating_add(1))
        );
        cycle = cycle.saturating_add(1);
    }
    clear_contract_values();
}
