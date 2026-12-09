//! Self-heal of the healer: restore corrupted self-image from known-good.
#![allow(missing_docs)]

use lovelacer::{
    RunOutcome, SelfHealConfig, clear_integrity_policy, clear_restore_flag, fnv1a64, run_self_heal,
};
use std::sync::Mutex;

static SELF_HEAL_TEST_LOCK: Mutex<()> = Mutex::new(());

fn guard() -> std::sync::MutexGuard<'static, ()> {
    SELF_HEAL_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[test]
fn self_heal_restores_corrupted_image() {
    let _lock = guard();
    clear_integrity_policy();
    clear_restore_flag();

    let dir = tempfile::tempdir().unwrap();
    let artifact = dir.path().join("self_image.bin");
    let good = dir.path().join("self_image.known_good");
    std::fs::write(&good, b"LOVELACER-GOOD").unwrap();
    std::fs::write(&artifact, b"CORRUPTED!!!!").unwrap();

    let report = run_self_heal(SelfHealConfig {
        known_good_path: good,
        artifact_path: Some(artifact.clone()),
        expected_digest: Some(fnv1a64(b"LOVELACER-GOOD")),
        config_path: None,
        expected_config_digest: None,
        reexec_after_image_restore: false,
        restart_budget: 2,
    })
    .expect("self_heal");

    assert!(report.image_restored);
    assert_eq!(report.image, RunOutcome::Success { restarts: 1 });
    assert_eq!(std::fs::read(&artifact).unwrap(), b"LOVELACER-GOOD");
    assert!(!report.reexec_requested);
}

#[test]
fn self_heal_clean_image_no_restore() {
    let _lock = guard();
    clear_integrity_policy();
    clear_restore_flag();

    let dir = tempfile::tempdir().unwrap();
    let artifact = dir.path().join("clean.bin");
    let good = dir.path().join("clean.known_good");
    std::fs::write(&good, b"CLEAN-IMAGE").unwrap();
    std::fs::write(&artifact, b"CLEAN-IMAGE").unwrap();

    let report = run_self_heal(SelfHealConfig {
        known_good_path: good,
        artifact_path: Some(artifact),
        expected_digest: Some(fnv1a64(b"CLEAN-IMAGE")),
        config_path: None,
        expected_config_digest: None,
        reexec_after_image_restore: false,
        restart_budget: 1,
    })
    .expect("self_heal");

    assert!(!report.image_restored);
    assert_eq!(report.image, RunOutcome::Success { restarts: 0 });
}

#[test]
fn self_heal_restores_config_sibling() {
    let _lock = guard();
    clear_integrity_policy();
    clear_restore_flag();

    let dir = tempfile::tempdir().unwrap();
    let image = dir.path().join("img.bin");
    let image_good = dir.path().join("img.good");
    std::fs::write(&image_good, b"IMG").unwrap();
    std::fs::write(&image, b"IMG").unwrap();

    let cfg = dir.path().join("lovelacer.kdl");
    let cfg_good = dir.path().join("lovelacer.kdl.known_good");
    std::fs::write(&cfg_good, b"strategy \"subprocess_supervisor\"\n").unwrap();
    std::fs::write(&cfg, b"CORRUPT").unwrap();

    let report = run_self_heal(SelfHealConfig {
        known_good_path: image_good,
        artifact_path: Some(image),
        expected_digest: Some(fnv1a64(b"IMG")),
        config_path: Some(cfg.clone()),
        expected_config_digest: Some(fnv1a64(b"strategy \"subprocess_supervisor\"\n")),
        reexec_after_image_restore: false,
        restart_budget: 2,
    })
    .expect("self_heal");

    assert_eq!(
        std::fs::read(&cfg).unwrap(),
        b"strategy \"subprocess_supervisor\"\n"
    );
    assert!(report.config.is_some());
}
