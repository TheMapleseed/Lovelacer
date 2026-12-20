//! Stress: healer heals itself under repeated corruption.

use lovelacer::{
    Engine, SelfCheckConfig, SelfHealConfig, TerminalPolicy, clear_integrity_policy,
    clear_restore_flag, clear_self_health_monitors, install_self_health_monitors, run_self_checks,
    run_self_heal, seal_bytes, sweep_self_health,
};
use std::time::Duration;

use crate::common::stress_guard;

fn confined_tempdir() -> tempfile::TempDir {
    let base = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join("lovelacer-self-heal-tmp");
    std::fs::create_dir_all(&base).unwrap();
    tempfile::tempdir_in(base).unwrap()
}

#[test]
fn stress_self_heal_on_self_storm() {
    let _g = stress_guard();
    clear_integrity_policy();
    clear_restore_flag();

    let dir = confined_tempdir();
    let artifact = dir.path().join("healer.bin");
    let good = dir.path().join("healer.known_good");
    let payload = b"LOVELACER-SELF-STABLE-IMAGE";
    std::fs::write(&good, payload).unwrap();
    let digest = seal_bytes(payload).expect("seal");

    let mut cycle = 0u32;
    while cycle < 64 {
        std::fs::write(&artifact, format!("broken-{cycle}-XXXXXXXX")).unwrap();
        clear_restore_flag();

        let before = run_self_checks(SelfCheckConfig {
            known_good_path: good.clone(),
            artifact_path: Some(artifact.clone()),
            expected_digest: Some(digest),
            config_path: None,
            expected_config_digest: None,
            require_nominal_mode: false,
        })
        .unwrap();
        assert!(!before.all_ok);

        let report = run_self_heal(SelfHealConfig {
            known_good_path: good.clone(),
            artifact_path: Some(artifact.clone()),
            expected_digest: Some(digest),
            config_path: None,
            expected_config_digest: None,
            reexec_after_image_restore: false,
            restart_budget: 3,
            allowed_path_roots: Vec::new(),
        })
        .unwrap();
        assert!(report.image_restored);
        assert_eq!(std::fs::read(&artifact).unwrap(), payload);

        let after = run_self_checks(SelfCheckConfig {
            known_good_path: good.clone(),
            artifact_path: Some(artifact.clone()),
            expected_digest: Some(digest),
            config_path: None,
            expected_config_digest: None,
            require_nominal_mode: false,
        })
        .unwrap();
        assert!(after.all_ok);
        cycle = cycle.saturating_add(1);
    }
}

#[test]
fn stress_bootstrap_engine_self_heal_loop() {
    let _g = stress_guard();
    clear_integrity_policy();
    clear_restore_flag();

    let dir = confined_tempdir();
    let artifact = dir.path().join("boot.bin");
    let good = dir.path().join("boot.good");
    std::fs::write(&good, b"BOOT-OK").unwrap();

    let mut cycle = 0u32;
    while cycle < 24 {
        std::fs::write(&artifact, b"BOOT-BAD").unwrap();
        let engine = Engine::builder()
            .self_heal_known_good(good.clone())
            .self_heal_artifact(artifact.clone())
            .self_heal_reexec(false)
            .terminal(TerminalPolicy::ReturnError)
            .in_process(true)
            .backoff(Duration::ZERO)
            .restart_budget(2)
            .build()
            .unwrap();
        assert_eq!(std::fs::read(&artifact).unwrap(), b"BOOT-OK");
        let _ = engine;
        cycle = cycle.saturating_add(1);
    }
}

#[test]
fn stress_self_health_monitor_detect_heal_cycle() {
    let _g = stress_guard();
    clear_self_health_monitors();

    let dir = confined_tempdir();
    let artifact = dir.path().join("mon.bin");
    let good = dir.path().join("mon.good");
    std::fs::write(&good, b"MON-OK").unwrap();
    std::fs::write(&artifact, b"MON-BAD").unwrap();
    let digest = seal_bytes(b"MON-OK").expect("seal");

    let mut cycle = 0u32;
    while cycle < 16 {
        std::fs::write(&artifact, b"MON-BAD").unwrap();
        clear_self_health_monitors();
        install_self_health_monitors(SelfCheckConfig {
            known_good_path: good.clone(),
            artifact_path: Some(artifact.clone()),
            expected_digest: Some(digest),
            config_path: None,
            expected_config_digest: None,
            require_nominal_mode: false,
        })
        .unwrap();
        assert!(sweep_self_health().failed >= 1);

        run_self_heal(SelfHealConfig {
            known_good_path: good.clone(),
            artifact_path: Some(artifact.clone()),
            expected_digest: Some(digest),
            config_path: None,
            expected_config_digest: None,
            reexec_after_image_restore: false,
            restart_budget: 2,
            allowed_path_roots: Vec::new(),
        })
        .unwrap();

        clear_self_health_monitors();
        install_self_health_monitors(SelfCheckConfig {
            known_good_path: good.clone(),
            artifact_path: Some(artifact.clone()),
            expected_digest: Some(digest),
            config_path: None,
            expected_config_digest: None,
            require_nominal_mode: false,
        })
        .unwrap();
        assert_eq!(sweep_self_health().failed, 0);
        cycle = cycle.saturating_add(1);
    }
    clear_self_health_monitors();
}
