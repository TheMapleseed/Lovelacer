//! FDIR battering: history ring, recovery blocks, N-version, health, integrity.

use lovelacer::{
    FAULT_HISTORY_CAPACITY, Fault, FaultKind, HealthMonitor, HealthMonitorParams, IntegrityPolicy,
    MAX_HEALTH_MONITORS, NVersionParams, NVersionPolicy, NVersionSet, RecordFaultParams,
    RecoveryBlock, RecoveryBlockParams, SelfHealConfig, clear_fault_history, clear_health_monitors,
    clear_integrity_policy, clear_restore_flag, fault_history, fault_history_len, record_fault,
    register_health_monitor, run_health_monitors, run_n_version, run_recovery_block, run_self_heal,
    seal_bytes, set_integrity_policy,
};
use std::sync::atomic::{AtomicU32, Ordering};

use crate::common::{BATTERY_ITERS, stress_guard};

#[test]
fn stress_fault_history_ring_wraps() {
    let _g = stress_guard();
    clear_fault_history();

    let mut i = 0u32;
    let total = (FAULT_HISTORY_CAPACITY as u32)
        .saturating_mul(3)
        .saturating_add(7);
    while i < total {
        let fault = Fault::new(FaultKind::Reported, format!("wrap-{i}"));
        record_fault(RecordFaultParams {
            unit: "stress_hist",
            fault: &fault,
        });
        i = i.saturating_add(1);
    }
    assert_eq!(fault_history_len(), FAULT_HISTORY_CAPACITY);
    let hist = fault_history();
    assert_eq!(hist.first().map(|r| r.unit.as_str()), Some("stress_hist"));
    // Oldest retained should be near the end of the overflow window.
    let first_seq = hist.first().map(|r| r.sequence).unwrap();
    let last_seq = hist.last().map(|r| r.sequence).unwrap();
    assert!(last_seq > first_seq);
    assert_eq!(
        last_seq.saturating_sub(first_seq) + 1,
        FAULT_HISTORY_CAPACITY as u64
    );
    clear_fault_history();
}

#[test]
fn stress_recovery_block_alternates() {
    let _g = stress_guard();
    clear_fault_history();
    static STAGE: AtomicU32 = AtomicU32::new(0);

    fn primary() -> Result<(), String> {
        STAGE.store(1, Ordering::SeqCst);
        Err("primary".into())
    }
    fn alt1() -> Result<(), String> {
        STAGE.store(2, Ordering::SeqCst);
        Err("alt1".into())
    }
    fn alt2() -> Result<(), String> {
        STAGE.store(3, Ordering::SeqCst);
        Ok(())
    }
    fn accept() -> Result<(), String> {
        if STAGE.load(Ordering::SeqCst) == 3 {
            Ok(())
        } else {
            Err("reject".into())
        }
    }

    let block = RecoveryBlock::new(RecoveryBlockParams {
        name: "stress_rb".into(),
        primary,
        alternates: &[alt1, alt2],
        acceptance: accept,
    })
    .unwrap();

    let mut cycle = 0u32;
    while cycle < BATTERY_ITERS {
        STAGE.store(0, Ordering::SeqCst);
        let report = run_recovery_block(&block).unwrap();
        assert_eq!(report.accepted_index, 2);
        assert_eq!(report.attempts, 3);
        cycle = cycle.saturating_add(1);
    }
}

#[test]
fn stress_n_version_majority_and_disagreement() {
    let _g = stress_guard();

    fn good_a() -> Result<String, String> {
        Ok("ok".into())
    }
    fn good_b() -> Result<String, String> {
        Ok("ok".into())
    }
    fn bad() -> Result<String, String> {
        Ok("nope".into())
    }
    fn fail() -> Result<String, String> {
        Err("down".into())
    }

    let majority = NVersionSet::new(NVersionParams {
        name: "stress_nv_maj".into(),
        versions: &[good_a, bad, good_b],
        policy: NVersionPolicy::Majority,
    })
    .unwrap();
    let unanimous_fail = NVersionSet::new(NVersionParams {
        name: "stress_nv_uni".into(),
        versions: &[good_a, bad],
        policy: NVersionPolicy::Unanimous,
    })
    .unwrap();
    let first = NVersionSet::new(NVersionParams {
        name: "stress_nv_first".into(),
        versions: &[fail, good_a],
        policy: NVersionPolicy::FirstSuccess,
    })
    .unwrap();

    let mut cycle = 0u32;
    while cycle < BATTERY_ITERS {
        let report = run_n_version(&majority).unwrap();
        assert_eq!(report.result, "ok");
        assert_eq!(report.successes, 3);
        assert!(run_n_version(&unanimous_fail).is_err());
        let first_report = run_n_version(&first).unwrap();
        assert_eq!(first_report.result, "ok");
        assert_eq!(first_report.chosen_index, 1);
        cycle = cycle.saturating_add(1);
    }
}

#[test]
fn stress_health_monitor_capacity_and_sweep() {
    let _g = stress_guard();
    clear_health_monitors();
    clear_fault_history();

    fn ok() -> Result<(), String> {
        Ok(())
    }
    fn bad() -> Result<(), String> {
        Err("sick".into())
    }

    // Fill to capacity with unique names.
    let mut index = 0usize;
    while index < MAX_HEALTH_MONITORS {
        let name = format!("stress_hm_{index}");
        let check = if index % 4 == 0 { bad } else { ok };
        register_health_monitor(HealthMonitor::new(HealthMonitorParams { name, check })).unwrap();
        index = index.saturating_add(1);
    }
    assert!(
        register_health_monitor(HealthMonitor::new(HealthMonitorParams {
            name: "overflow".into(),
            check: ok,
        }))
        .is_err()
    );

    let mut sweep = 0u32;
    while sweep < 32 {
        clear_fault_history();
        let report = run_health_monitors();
        assert_eq!(report.passed + report.failed, MAX_HEALTH_MONITORS as u32);
        assert!(report.failed >= 1);
        assert_eq!(fault_history_len(), report.failed as usize);
        sweep = sweep.saturating_add(1);
    }
    clear_health_monitors();
}

#[test]
fn stress_self_heal_and_integrity_churn() {
    use lovelacer::{Engine, RunOutcome, StrategyKind, TerminalPolicy, register_unit};
    use std::time::Duration;

    let _g = stress_guard();
    clear_integrity_policy();
    clear_restore_flag();

    fn noop() -> Result<(), String> {
        Ok(())
    }
    register_unit("stress_integrity", noop);

    let mut cycle = 0u32;
    while cycle < 48 {
        let dir = tempfile::tempdir().unwrap();
        let artifact = dir.path().join("img.bin");
        let good = dir.path().join("img.good");
        std::fs::write(&good, b"STRESS-GOOD").unwrap();
        std::fs::write(&artifact, b"STRESS-BAD!").unwrap();

        let report = run_self_heal(SelfHealConfig {
            known_good_path: good.clone(),
            artifact_path: Some(artifact.clone()),
            expected_digest: Some(seal_bytes(b"STRESS-GOOD").expect("seal")),
            config_path: None,
            expected_config_digest: None,
            reexec_after_image_restore: false,
            restart_budget: 2,
            allowed_path_roots: Vec::new(),
        })
        .unwrap();
        assert!(report.image_restored);
        assert_eq!(std::fs::read(&artifact).unwrap(), b"STRESS-GOOD");

        // Corrupt again; binary-integrity strategy restores before unit success.
        std::fs::write(&artifact, b"CORRUPT!!!!").unwrap();
        set_integrity_policy(IntegrityPolicy {
            artifact_path: Some(artifact.clone()),
            known_good_path: Some(good),
            expected_digest: Some(seal_bytes(b"STRESS-GOOD").expect("seal")),
            allowed_path_roots: Vec::new(),
        });
        let engine = Engine::builder()
            .strategy(StrategyKind::BinaryIntegrity)
            .terminal(TerminalPolicy::ReturnError)
            .backoff(Duration::ZERO)
            .restart_budget(2)
            .build()
            .unwrap();
        assert_eq!(
            engine.run_unit("stress_integrity").unwrap(),
            RunOutcome::Success { restarts: 1 }
        );
        assert_eq!(std::fs::read(&artifact).unwrap(), b"STRESS-GOOD");
        clear_integrity_policy();
        cycle = cycle.saturating_add(1);
    }
    clear_integrity_policy();
    clear_restore_flag();
}
