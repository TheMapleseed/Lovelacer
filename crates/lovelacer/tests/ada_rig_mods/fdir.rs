//! D1–D4 active; D5–D9 ignored scaffolds.

use lovelacer::{
    CheckpointHooks, CheckpointHooksParams, Engine, IntegrityPolicy, RunOutcome, SelfHealConfig,
    StrategyKind, TerminalPolicy, clear_checkpoints, clear_integrity_policy, clear_restore_flag,
    fnv1a64, register_checkpoint_hooks, register_unit, run_self_heal, set_integrity_policy,
};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

static FDIR_LOCK: Mutex<()> = Mutex::new(());

#[test]
fn d1_kill_restart_in_process() {
    static N: AtomicU32 = AtomicU32::new(0);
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
    let _g = FDIR_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    clear_checkpoints();
    static VALUE: AtomicU32 = AtomicU32::new(3);
    static CALLS: AtomicU32 = AtomicU32::new(0);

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
    let _g = FDIR_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    clear_integrity_policy();
    let dir = tempfile::tempdir().unwrap();
    let artifact = dir.path().join("a.bin");
    let good = dir.path().join("g.bin");
    std::fs::write(&good, b"GOOD").unwrap();
    std::fs::write(&artifact, b"BAD!").unwrap();
    set_integrity_policy(IntegrityPolicy {
        artifact_path: Some(artifact.clone()),
        known_good_path: Some(good),
        expected_digest: Some(fnv1a64(b"GOOD")),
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
    let _g = FDIR_LOCK.lock().unwrap_or_else(|p| p.into_inner());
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
        expected_digest: Some(fnv1a64(b"SELF-OK")),
        config_path: None,
        expected_config_digest: None,
        reexec_after_image_restore: false,
        restart_budget: 2,
    })
    .unwrap();
    assert!(report.image_restored);
    assert_eq!(std::fs::read(artifact).unwrap(), b"SELF-OK");
}

#[test]
#[ignore = "Ada featureset D5: recovery blocks not implemented"]
fn d5_recovery_blocks() {
    panic!("implement Randell recovery blocks");
}

#[test]
#[ignore = "Ada featureset D6: N-version execution not implemented"]
fn d6_n_version() {
    panic!("implement N-version execution");
}

#[test]
#[ignore = "Ada featureset D7: periodic health monitors not implemented"]
fn d7_health_monitors() {
    panic!("implement periodic health monitors");
}

#[test]
#[ignore = "Ada featureset D8: fault history / telemetry not implemented"]
fn d8_fault_history() {
    panic!("implement fault history / telemetry");
}

#[test]
#[ignore = "Ada featureset D9: mode management not implemented"]
fn d9_mode_management() {
    panic!("implement nominal/degraded/safe modes");
}
