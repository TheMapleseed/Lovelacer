//! Heal-path battering: restart storms, budgets, windows, contracts.

use lovelacer::{
    Engine, FAULT_HISTORY_CAPACITY, RestartWindowParams, RunOutcome, StrategyKind, TerminalPolicy,
    UnitContract, clear_contracts, clear_fault_history, fault_history_len, register_contract,
    register_unit,
};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use crate::common::{BATTERY_ITERS, stress_engine, stress_guard};

#[test]
fn stress_restart_storm_recovers_every_cycle() {
    let _g = stress_guard();
    clear_fault_history();
    static N: AtomicU32 = AtomicU32::new(0);
    N.store(0, Ordering::SeqCst);

    fn flaky() -> Result<(), String> {
        // Fail every odd call so each engine run needs exactly one restart.
        let n = N.fetch_add(1, Ordering::SeqCst);
        if n % 2 == 0 {
            Err("storm".into())
        } else {
            Ok(())
        }
    }
    register_unit("stress_storm", flaky);
    let engine = stress_engine(3);

    let mut cycle = 0u32;
    while cycle < BATTERY_ITERS {
        assert_eq!(
            engine.run_unit("stress_storm").unwrap(),
            RunOutcome::Success { restarts: 1 },
            "cycle {cycle}"
        );
        cycle = cycle.saturating_add(1);
    }
    // Ring buffer stays bounded under a multi-capacity storm.
    assert_eq!(fault_history_len(), FAULT_HISTORY_CAPACITY);
}

#[test]
fn stress_budget_exhaustion_is_deterministic() {
    let _g = stress_guard();
    static N: AtomicU32 = AtomicU32::new(0);
    N.store(0, Ordering::SeqCst);

    fn always() -> Result<(), String> {
        N.fetch_add(1, Ordering::SeqCst);
        Err("never".into())
    }
    register_unit("stress_budget", always);

    let mut round = 0u32;
    while round < 32 {
        let engine = stress_engine(2);
        let err = engine.run_unit("stress_budget").unwrap_err();
        assert!(
            matches!(err, lovelacer::Error::BudgetExhausted { .. }),
            "round {round}: {err}"
        );
        round = round.saturating_add(1);
    }
}

#[test]
fn stress_restart_window_blocks_burst() {
    let _g = stress_guard();
    static N: AtomicU32 = AtomicU32::new(0);
    N.store(0, Ordering::SeqCst);

    fn always() -> Result<(), String> {
        N.fetch_add(1, Ordering::SeqCst);
        Err("burst".into())
    }
    register_unit("stress_window", always);

    let engine = Engine::builder()
        .in_process(true)
        .restart_budget(20)
        .restart_window(RestartWindowParams {
            window: Duration::from_secs(60),
            max: 2,
        })
        .terminal(TerminalPolicy::ReturnError)
        .backoff(Duration::ZERO)
        .build()
        .unwrap();

    let mut round = 0u32;
    while round < 16 {
        N.store(0, Ordering::SeqCst);
        let err = engine.run_unit("stress_window").unwrap_err();
        assert!(matches!(err, lovelacer::Error::BudgetExhausted { .. }));
        // Window max=2 ⇒ at most a few attempts before window blocks further restarts.
        assert!(
            N.load(Ordering::SeqCst) <= 4,
            "unexpected attempt count {}",
            N.load(Ordering::SeqCst)
        );
        round = round.saturating_add(1);
    }
}

#[test]
fn stress_contracts_recovery_storm() {
    let _g = stress_guard();
    clear_contracts();
    static READY: AtomicU32 = AtomicU32::new(0);

    fn unit() -> Result<(), String> {
        Ok(())
    }
    fn pre() -> Result<(), String> {
        if READY.load(Ordering::SeqCst) == 0 {
            Err("not ready".into())
        } else {
            Ok(())
        }
    }
    fn recover() -> Result<(), String> {
        READY.store(1, Ordering::SeqCst);
        Ok(())
    }

    register_unit("stress_contract", unit);
    register_contract(
        UnitContract::new("stress_contract")
            .precondition(pre)
            .recovery(recover),
    );

    let engine = Engine::builder()
        .strategy(StrategyKind::ContractsRecovery)
        .terminal(TerminalPolicy::ReturnError)
        .backoff(Duration::ZERO)
        .restart_budget(3)
        .build()
        .unwrap();

    let mut cycle = 0u32;
    while cycle < BATTERY_ITERS {
        READY.store(0, Ordering::SeqCst);
        assert_eq!(
            engine.run_unit("stress_contract").unwrap(),
            RunOutcome::Success { restarts: 1 }
        );
        cycle = cycle.saturating_add(1);
    }
    clear_contracts();
}

#[test]
fn stress_degrade_mode_storm() {
    let _g = stress_guard();
    use lovelacer::{SystemMode, current_mode, reset_mode};

    static N: AtomicU32 = AtomicU32::new(0);
    fn fail() -> Result<(), String> {
        N.fetch_add(1, Ordering::SeqCst);
        Err("degrade me".into())
    }
    register_unit("stress_degrade", fail);

    let mut round = 0u32;
    while round < 64 {
        reset_mode(lovelacer::MODE_RESET_CONFIRM).expect("reset");
        N.store(0, Ordering::SeqCst);
        let engine = Engine::builder()
            .in_process(true)
            .terminal(TerminalPolicy::Degrade)
            .restart_budget(0)
            .backoff(Duration::ZERO)
            .build()
            .unwrap();
        match engine.run_unit("stress_degrade").unwrap() {
            RunOutcome::Degraded { restarts, .. } => assert_eq!(restarts, 0),
            other => panic!("expected Degraded, got {other:?}"),
        }
        assert_eq!(current_mode(), SystemMode::Degraded);
        round = round.saturating_add(1);
    }
    reset_mode(lovelacer::MODE_RESET_CONFIRM).expect("reset");
}

#[test]
fn stress_run_units_batch() {
    let _g = stress_guard();
    static A: AtomicU32 = AtomicU32::new(0);
    static B: AtomicU32 = AtomicU32::new(0);
    A.store(0, Ordering::SeqCst);
    B.store(0, Ordering::SeqCst);

    fn ua() -> Result<(), String> {
        if A.fetch_add(1, Ordering::SeqCst) == 0 {
            Err("a".into())
        } else {
            Ok(())
        }
    }
    fn ub() -> Result<(), String> {
        if B.fetch_add(1, Ordering::SeqCst) == 0 {
            Err("b".into())
        } else {
            Ok(())
        }
    }
    register_unit("stress_batch_a", ua);
    register_unit("stress_batch_b", ub);

    let engine = stress_engine(3);
    let mut cycle = 0u32;
    while cycle < 64 {
        A.store(0, Ordering::SeqCst);
        B.store(0, Ordering::SeqCst);
        let results = engine
            .run_units(&["stress_batch_a", "stress_batch_b"])
            .unwrap();
        assert_eq!(results.len(), 2);
        assert_eq!(results[0].outcome, RunOutcome::Success { restarts: 1 });
        assert_eq!(results[1].outcome, RunOutcome::Success { restarts: 1 });
        cycle = cycle.saturating_add(1);
    }
}
