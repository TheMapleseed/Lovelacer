//! Tests for contracts, checkpoint, integrity, multi-unit, and restart windows.
#![allow(missing_docs)]

use lovelacer::{
    CheckpointHooks, CheckpointHooksParams, Engine, IntegrityPolicy, RestartWindowParams,
    RunOutcome, StrategyKind, TerminalPolicy, UnitContract, clear_checkpoints, clear_contracts,
    clear_integrity_policy, register_checkpoint_hooks, register_contract, register_unit,
    seal_bytes, set_integrity_policy,
};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

#[test]
fn contracts_recovery_heals_precondition() {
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

    register_unit("contract_unit", unit);
    register_contract(
        UnitContract::new("contract_unit")
            .precondition(pre)
            .recovery(recover),
    );

    let engine = Engine::builder()
        .strategy(StrategyKind::ContractsRecovery)
        .restart_budget(3)
        .terminal(TerminalPolicy::ReturnError)
        .backoff(Duration::ZERO)
        .build()
        .unwrap();

    let outcome = engine.run_unit("contract_unit").unwrap();
    assert_eq!(outcome, RunOutcome::Success { restarts: 1 });
    clear_contracts();
}

#[test]
fn checkpoint_rollback_restores_state() {
    clear_checkpoints();
    static VALUE: AtomicU32 = AtomicU32::new(7);

    fn snapshot() -> Result<Vec<u8>, String> {
        Ok(VALUE.load(Ordering::SeqCst).to_le_bytes().to_vec())
    }
    fn restore(bytes: &[u8]) -> Result<(), String> {
        if bytes.len() != 4 {
            return Err("bad checkpoint".into());
        }
        let mut arr = [0u8; 4];
        arr.copy_from_slice(bytes);
        VALUE.store(u32::from_le_bytes(arr), Ordering::SeqCst);
        Ok(())
    }
    fn unit() -> Result<(), String> {
        let v = VALUE.load(Ordering::SeqCst);
        if v != 7 {
            // Corrupt then fail once so heal restores.
            VALUE.store(99, Ordering::SeqCst);
            return Err("corrupted".into());
        }
        // First call: corrupt for next attempt path using attempt counter file style
        static CALLS: AtomicU32 = AtomicU32::new(0);
        let n = CALLS.fetch_add(1, Ordering::SeqCst);
        if n == 0 {
            VALUE.store(99, Ordering::SeqCst);
            Err("boom".into())
        } else {
            Ok(())
        }
    }

    register_unit("ckpt_unit", unit);
    register_checkpoint_hooks(CheckpointHooks::new(CheckpointHooksParams {
        unit: "ckpt_unit".into(),
        snapshot,
        restore,
    }));

    let engine = Engine::builder()
        .strategy(StrategyKind::CheckpointRollback)
        .restart_budget(3)
        .terminal(TerminalPolicy::ReturnError)
        .backoff(Duration::ZERO)
        .build()
        .unwrap();

    let outcome = engine.run_unit("ckpt_unit").unwrap();
    assert_eq!(outcome, RunOutcome::Success { restarts: 1 });
    assert_eq!(VALUE.load(Ordering::SeqCst), 7);
    clear_checkpoints();
}

#[test]
fn binary_integrity_restores_known_good() {
    // Global integrity policy — keep this test isolated from siblings.
    static LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _g = LOCK.lock().unwrap_or_else(|p| p.into_inner());
    clear_integrity_policy();
    let dir = tempfile::tempdir().unwrap();
    let artifact = dir.path().join("artifact.bin");
    let good = dir.path().join("good.bin");
    std::fs::write(&good, b"GOODDATA").unwrap();
    std::fs::write(&artifact, b"BAD!!!!!").unwrap();

    let expected = seal_bytes(b"GOODDATA").expect("seal");
    set_integrity_policy(IntegrityPolicy {
        artifact_path: Some(artifact.clone()),
        known_good_path: Some(good),
        expected_digest: Some(expected),
        allowed_path_roots: Vec::new(),
    });

    fn unit() -> Result<(), String> {
        Ok(())
    }
    register_unit("integrity_unit", unit);

    let engine = Engine::builder()
        .strategy(StrategyKind::BinaryIntegrity)
        .restart_budget(2)
        .terminal(TerminalPolicy::ReturnError)
        .backoff(Duration::ZERO)
        .build()
        .unwrap();

    let outcome = engine.run_unit("integrity_unit").unwrap();
    assert_eq!(outcome, RunOutcome::Success { restarts: 1 });
    assert_eq!(std::fs::read(&artifact).unwrap(), b"GOODDATA");
    clear_integrity_policy();
}

#[test]
fn run_units_sequential() {
    fn a() -> Result<(), String> {
        Ok(())
    }
    fn b() -> Result<(), String> {
        Ok(())
    }
    register_unit("multi_a", a);
    register_unit("multi_b", b);

    let engine = Engine::builder()
        .in_process(true)
        .terminal(TerminalPolicy::ReturnError)
        .build()
        .unwrap();

    let results = engine.run_units(&["multi_a", "multi_b"]).unwrap();
    assert_eq!(results.len(), 2);
    assert_eq!(results[0].unit, "multi_a");
    assert_eq!(results[1].outcome, RunOutcome::Success { restarts: 0 });
}

#[test]
fn restart_window_blocks_excess_restarts() {
    static N: AtomicU32 = AtomicU32::new(0);
    fn always_fail() -> Result<(), String> {
        N.fetch_add(1, Ordering::SeqCst);
        Err("nope".into())
    }
    register_unit("window_fail", always_fail);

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

    let err = engine.run_unit("window_fail").unwrap_err();
    assert!(matches!(err, lovelacer::Error::BudgetExhausted { .. }));
    // First attempt + one restart heal allowed by window_max=1, then blocked.
    assert!(N.load(Ordering::SeqCst) >= 2);
}
