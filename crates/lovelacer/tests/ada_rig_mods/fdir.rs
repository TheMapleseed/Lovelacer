//! D1–D5, D7–D9 active; D6 ignored scaffold.

use lovelacer::{
    CheckpointHooks, CheckpointHooksParams, Engine, HealthMonitor, HealthMonitorParams,
    IntegrityPolicy, ModeRequest, RecoveryBlock, RecoveryBlockParams, RunOutcome, SelfHealConfig,
    StrategyKind, SystemMode, TerminalPolicy, clear_checkpoints, clear_fault_history,
    clear_health_monitors, clear_integrity_policy, clear_restore_flag, current_mode, fault_history,
    register_checkpoint_hooks, register_health_monitor, register_unit, request_mode, reset_mode,
    run_health_monitors, run_recovery_block, run_self_heal, seal_bytes, set_integrity_policy,
};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use crate::common::rig_guard;

#[test]
fn d1_kill_restart_in_process() {
    let _g = rig_guard();
    static N: AtomicU32 = AtomicU32::new(0);
    N.store(0, Ordering::SeqCst);
    fn unit() -> Result<(), String> {
        if N.fetch_add(1, Ordering::SeqCst) == 0 {
            Err("boom".into())
        } else {
            Ok(())
        }
    }
    register_unit("rig_d1", unit);
    let engine = Engine::builder()
        .in_process(true)
        .terminal(TerminalPolicy::ReturnError)
        .backoff(Duration::ZERO)
        .build()
        .unwrap();
    assert_eq!(
        engine.run_unit("rig_d1").unwrap(),
        RunOutcome::Success { restarts: 1 }
    );
}

#[test]
fn d2_checkpoint_rollback() {
    let _g = rig_guard();
    clear_checkpoints();
    static VALUE: AtomicU32 = AtomicU32::new(3);
    static CALLS: AtomicU32 = AtomicU32::new(0);
    VALUE.store(3, Ordering::SeqCst);
    CALLS.store(0, Ordering::SeqCst);

    fn snapshot() -> Result<Vec<u8>, String> {
        Ok(VALUE.load(Ordering::SeqCst).to_le_bytes().to_vec())
    }
    fn restore(bytes: &[u8]) -> Result<(), String> {
        let mut arr = [0u8; 4];
        arr.copy_from_slice(bytes);
        VALUE.store(u32::from_le_bytes(arr), Ordering::SeqCst);
        Ok(())
    }
    fn unit() -> Result<(), String> {
        let n = CALLS.fetch_add(1, Ordering::SeqCst);
        if n == 0 {
            VALUE.store(99, Ordering::SeqCst);
            Err("corrupt".into())
        } else {
            Ok(())
        }
    }

    register_unit("rig_d2", unit);
    register_checkpoint_hooks(CheckpointHooks::new(CheckpointHooksParams {
        unit: "rig_d2".into(),
        snapshot,
        restore,
    }));

    let engine = Engine::builder()
        .strategy(StrategyKind::CheckpointRollback)
        .terminal(TerminalPolicy::ReturnError)
        .backoff(Duration::ZERO)
        .build()
        .unwrap();
    assert_eq!(
        engine.run_unit("rig_d2").unwrap(),
        RunOutcome::Success { restarts: 1 }
    );
    clear_checkpoints();
}

#[test]
fn d3_binary_integrity() {
    let _g = rig_guard();
    clear_integrity_policy();
    let dir = tempfile::tempdir().unwrap();
    let artifact = dir.path().join("a.bin");
    let good = dir.path().join("g.bin");
    std::fs::write(&good, b"GOOD").unwrap();
    std::fs::write(&artifact, b"BAD!").unwrap();
    set_integrity_policy(IntegrityPolicy {
        artifact_path: Some(artifact.clone()),
        known_good_path: Some(good),
        expected_digest: Some(seal_bytes(b"GOOD").expect("seal")),
        allowed_path_roots: Vec::new(),
    });
    fn unit() -> Result<(), String> {
        Ok(())
    }
    register_unit("rig_d3", unit);
    let engine = Engine::builder()
        .strategy(StrategyKind::BinaryIntegrity)
        .terminal(TerminalPolicy::ReturnError)
        .backoff(Duration::ZERO)
        .build()
        .unwrap();
    assert_eq!(
        engine.run_unit("rig_d3").unwrap(),
        RunOutcome::Success { restarts: 1 }
    );
    clear_integrity_policy();
}

#[test]
fn d4_self_heal_image() {
    let _g = rig_guard();
    clear_integrity_policy();
    clear_restore_flag();
    let dir = tempfile::tempdir().unwrap();
    let artifact = dir.path().join("self.bin");
    let good = dir.path().join("self.good");
    std::fs::write(&good, b"SELF-OK").unwrap();
    std::fs::write(&artifact, b"SELF-BAD").unwrap();
    let report = run_self_heal(SelfHealConfig {
        known_good_path: good,
        artifact_path: Some(artifact.clone()),
        expected_digest: Some(seal_bytes(b"SELF-OK").expect("seal")),
        config_path: None,
        expected_config_digest: None,
        reexec_after_image_restore: false,
        restart_budget: 2,
        allowed_path_roots: Vec::new(),
    })
    .unwrap();
    assert!(report.image_restored);
    assert_eq!(std::fs::read(artifact).unwrap(), b"SELF-OK");
}

#[test]
fn d5_recovery_blocks() {
    let _g = rig_guard();
    clear_fault_history();
    static STAGE: AtomicU32 = AtomicU32::new(0);
    STAGE.store(0, Ordering::SeqCst);

    fn primary() -> Result<(), String> {
        STAGE.store(1, Ordering::SeqCst);
        Err("primary failed".into())
    }
    fn alternate() -> Result<(), String> {
        STAGE.store(2, Ordering::SeqCst);
        Ok(())
    }
    fn accept() -> Result<(), String> {
        if STAGE.load(Ordering::SeqCst) == 2 {
            Ok(())
        } else {
            Err("not alternate".into())
        }
    }

    let block = RecoveryBlock::new(RecoveryBlockParams {
        name: "rig_d5".into(),
        primary,
        alternates: &[alternate],
        acceptance: accept,
    })
    .unwrap();
    let report = run_recovery_block(&block).unwrap();
    assert_eq!(report.accepted_index, 1);
    assert_eq!(report.attempts, 2);
    assert!(fault_history().iter().any(|record| record.unit == "rig_d5"));
}

#[test]
fn d6_n_version() {
    use lovelacer::{NVersionParams, NVersionPolicy, NVersionSet, run_n_version};

    let _g = rig_guard();
    clear_fault_history();

    fn v1() -> Result<String, String> {
        Ok("42".into())
    }
    fn v2() -> Result<String, String> {
        Err("boom".into())
    }
    fn v3() -> Result<String, String> {
        Ok("42".into())
    }

    let set = NVersionSet::new(NVersionParams {
        name: "rig_d6".into(),
        versions: &[v1, v2, v3],
        policy: NVersionPolicy::Majority,
    })
    .unwrap();
    let report = run_n_version(&set).unwrap();
    assert_eq!(report.result, "42");
    assert_eq!(report.successes, 2);
    assert_eq!(report.failures, 1);
    assert_eq!(report.chosen_index, 0);
}

#[test]
fn d7_health_monitors() {
    let _g = rig_guard();
    clear_health_monitors();
    clear_fault_history();
    static OK: AtomicU32 = AtomicU32::new(0);
    OK.store(0, Ordering::SeqCst);

    fn healthy() -> Result<(), String> {
        OK.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
    fn sick() -> Result<(), String> {
        Err("temp high".into())
    }

    register_health_monitor(HealthMonitor::new(HealthMonitorParams {
        name: "rig_d7_ok".into(),
        check: healthy,
    }))
    .unwrap();
    register_health_monitor(HealthMonitor::new(HealthMonitorParams {
        name: "rig_d7_bad".into(),
        check: sick,
    }))
    .unwrap();

    let report = run_health_monitors();
    assert_eq!(report.passed, 1);
    assert_eq!(report.failed, 1);
    assert_eq!(report.failed_names, vec!["rig_d7_bad".to_string()]);
    assert_eq!(
        fault_history()
            .iter()
            .filter(|record| record.unit == "rig_d7_bad")
            .count(),
        1
    );
    clear_health_monitors();
}

#[test]
fn d8_fault_history() {
    let _g = rig_guard();
    clear_fault_history();
    static N: AtomicU32 = AtomicU32::new(0);
    N.store(0, Ordering::SeqCst);
    fn unit() -> Result<(), String> {
        if N.fetch_add(1, Ordering::SeqCst) == 0 {
            Err("boom".into())
        } else {
            Ok(())
        }
    }
    register_unit("rig_d8", unit);
    let engine = Engine::builder()
        .in_process(true)
        .terminal(TerminalPolicy::ReturnError)
        .backoff(Duration::ZERO)
        .build()
        .unwrap();
    let _ = engine.run_unit("rig_d8").unwrap();
    let history = fault_history();
    assert!(
        history.iter().any(|record| record.unit == "rig_d8"),
        "expected rig_d8 in history, got {history:?}"
    );
    clear_fault_history();
}

#[test]
fn d9_mode_management() {
    let _g = rig_guard();
    reset_mode(lovelacer::MODE_RESET_CONFIRM).expect("reset");
    assert_eq!(current_mode(), SystemMode::Nominal);
    assert_eq!(
        request_mode(ModeRequest {
            mode: SystemMode::Degraded,
            allow_upgrade: false,
        })
        .unwrap(),
        SystemMode::Degraded
    );
    assert_eq!(
        request_mode(ModeRequest {
            mode: SystemMode::Safe,
            allow_upgrade: false,
        })
        .unwrap(),
        SystemMode::Safe
    );
    assert!(
        request_mode(ModeRequest {
            mode: SystemMode::Nominal,
            allow_upgrade: false,
        })
        .is_err()
    );
    assert_eq!(
        request_mode(ModeRequest {
            mode: SystemMode::Nominal,
            allow_upgrade: true,
        })
        .unwrap(),
        SystemMode::Nominal
    );

    static N: AtomicU32 = AtomicU32::new(0);
    N.store(0, Ordering::SeqCst);
    fn always_fail() -> Result<(), String> {
        N.fetch_add(1, Ordering::SeqCst);
        Err("fail".into())
    }
    register_unit("rig_d9", always_fail);
    let engine = Engine::builder()
        .in_process(true)
        .terminal(TerminalPolicy::Degrade)
        .restart_budget(0)
        .backoff(Duration::ZERO)
        .build()
        .unwrap();
    match engine.run_unit("rig_d9").unwrap() {
        RunOutcome::Degraded { .. } => {}
        other => panic!("expected Degraded, got {other:?}"),
    }
    assert_eq!(current_mode(), SystemMode::Degraded);
    reset_mode(lovelacer::MODE_RESET_CONFIRM).expect("reset");
}
