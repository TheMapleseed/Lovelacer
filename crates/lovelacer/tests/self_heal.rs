//! Self-heal of the healer + built-in self-checks.
#![allow(missing_docs)]
#![allow(clippy::expect_used)]
#![allow(clippy::unwrap_used)]
#![allow(clippy::too_many_arguments)]

use lovelacer::{
    Engine, RunOutcome, SELF_CONFIG_UNIT, SELF_IMAGE_UNIT, SelfCheckConfig, SelfHealConfig,
    TerminalPolicy, cache_running_image_digest, clear_fault_history, clear_integrity_policy,
    clear_restore_flag, clear_self_health_monitors, fault_history, image_was_restored,
    install_self_health_monitors, load_kdl_str, path_matches_digest, reset_and_self_check,
    run_self_checks, run_self_heal, seal_bytes, sweep_self_health,
};
use std::sync::Mutex;
use std::time::Duration;

static SELF_HEAL_TEST_LOCK: Mutex<()> = Mutex::new(());

fn guard() -> std::sync::MutexGuard<'static, ()> {
    SELF_HEAL_TEST_LOCK
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn confined_tempdir() -> tempfile::TempDir {
    let base = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("target")
        .join("lovelacer-self-heal-tmp");
    std::fs::create_dir_all(&base).unwrap();
    tempfile::tempdir_in(base).unwrap()
}

fn write_pair(
    dir: &std::path::Path,
    name: &str,
    good: &[u8],
    bad: Option<&[u8]>,
) -> (std::path::PathBuf, std::path::PathBuf) {
    let artifact = dir.join(name);
    let known = dir.join(format!("{name}.known_good"));
    std::fs::write(&known, good).unwrap();
    std::fs::write(&artifact, bad.unwrap_or(good)).unwrap();
    (artifact, known)
}

#[test]
fn self_heal_restores_corrupted_image() {
    let _lock = guard();
    clear_integrity_policy();
    clear_restore_flag();

    let dir = confined_tempdir();
    let (artifact, good) = write_pair(
        dir.path(),
        "self_image.bin",
        b"LOVELACER-GOOD",
        Some(b"CORRUPTED!!!!"),
    );

    let report = run_self_heal(SelfHealConfig {
        known_good_path: good,
        artifact_path: Some(artifact.clone()),
        expected_digest: Some(seal_bytes(b"LOVELACER-GOOD").expect("seal")),
        config_path: None,
        expected_config_digest: None,
        reexec_after_image_restore: false,
        restart_budget: 2,
        allowed_path_roots: Vec::new(),
    })
    .expect("self_heal");

    assert!(report.image_restored);
    assert!(image_was_restored());
    assert_eq!(report.image, RunOutcome::Success { restarts: 1 });
    assert_eq!(std::fs::read(&artifact).unwrap(), b"LOVELACER-GOOD");
    assert!(!report.reexec_requested);
}

#[test]
fn self_heal_clean_image_no_restore() {
    let _lock = guard();
    clear_integrity_policy();
    clear_restore_flag();

    let dir = confined_tempdir();
    let (artifact, good) = write_pair(dir.path(), "clean.bin", b"CLEAN-IMAGE", None);

    let report = run_self_heal(SelfHealConfig {
        known_good_path: good,
        artifact_path: Some(artifact),
        expected_digest: Some(seal_bytes(b"CLEAN-IMAGE").expect("seal")),
        config_path: None,
        expected_config_digest: None,
        reexec_after_image_restore: false,
        restart_budget: 1,
        allowed_path_roots: Vec::new(),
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

    let dir = confined_tempdir();
    let (image, image_good) = write_pair(dir.path(), "img.bin", b"IMG", None);

    let cfg = dir.path().join("lovelacer.kdl");
    let cfg_good = dir.path().join("lovelacer.kdl.known_good");
    std::fs::write(&cfg_good, b"strategy \"subprocess_supervisor\"\n").unwrap();
    std::fs::write(&cfg, b"CORRUPT").unwrap();

    let report = run_self_heal(SelfHealConfig {
        known_good_path: image_good,
        artifact_path: Some(image),
        expected_digest: Some(seal_bytes(b"IMG").expect("seal")),
        config_path: Some(cfg.clone()),
        expected_config_digest: Some(
            seal_bytes(b"strategy \"subprocess_supervisor\"\n").expect("seal"),
        ),
        reexec_after_image_restore: false,
        restart_budget: 2,
        allowed_path_roots: Vec::new(),
    })
    .expect("self_heal");

    assert_eq!(
        std::fs::read(&cfg).unwrap(),
        b"strategy \"subprocess_supervisor\"\n"
    );
    assert!(report.config.is_some());
}

#[test]
fn self_heal_image_and_config_both_corrupt() {
    let _lock = guard();
    clear_integrity_policy();
    clear_restore_flag();
    clear_fault_history();

    let dir = confined_tempdir();
    let (image, image_good) = write_pair(dir.path(), "both.bin", b"HEALER-OK", Some(b"HEALER-BAD"));
    let cfg = dir.path().join("app.kdl");
    let cfg_good = dir.path().join("app.kdl.known_good");
    let cfg_bytes = b"lovelacer { strategy \"subprocess_supervisor\" }\n";
    std::fs::write(&cfg_good, cfg_bytes).unwrap();
    std::fs::write(&cfg, b"BAD-CONFIG").unwrap();

    let report = run_self_heal(SelfHealConfig {
        known_good_path: image_good,
        artifact_path: Some(image.clone()),
        expected_digest: Some(seal_bytes(b"HEALER-OK").expect("seal")),
        config_path: Some(cfg.clone()),
        expected_config_digest: Some(seal_bytes(cfg_bytes).expect("seal")),
        reexec_after_image_restore: false,
        restart_budget: 3,
        allowed_path_roots: Vec::new(),
    })
    .unwrap();

    assert!(report.image_restored);
    assert_eq!(std::fs::read(&image).unwrap(), b"HEALER-OK");
    assert_eq!(std::fs::read(&cfg).unwrap(), cfg_bytes);
    assert_eq!(report.config, Some(RunOutcome::Success { restarts: 1 }));
}

#[test]
fn self_heal_repeated_corruption_storm() {
    let _lock = guard();
    clear_integrity_policy();
    clear_restore_flag();

    let dir = confined_tempdir();
    let (artifact, good) = write_pair(dir.path(), "storm.bin", b"STABLE-SELF", None);
    let digest = seal_bytes(b"STABLE-SELF").expect("seal");

    let mut round = 0u32;
    while round < 32 {
        std::fs::write(&artifact, format!("CORRUPT-{round}")).unwrap();
        clear_restore_flag();
        let report = run_self_heal(SelfHealConfig {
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
        assert!(report.image_restored, "round {round}");
        assert_eq!(std::fs::read(&artifact).unwrap(), b"STABLE-SELF");
        round = round.saturating_add(1);
    }
}

#[test]
fn engine_bootstrap_self_heal_restores_artifact() {
    let _lock = guard();
    clear_integrity_policy();
    clear_restore_flag();

    let dir = confined_tempdir();
    let (artifact, good) = write_pair(
        dir.path(),
        "boot.bin",
        b"BOOTSTRAP-GOOD",
        Some(b"BOOTSTRAP-BAD"),
    );

    let engine = Engine::builder()
        .self_heal_known_good(good)
        .self_heal_artifact(artifact.clone())
        .self_heal_reexec(false)
        .terminal(TerminalPolicy::ReturnError)
        .in_process(true)
        .backoff(Duration::ZERO)
        .build()
        .unwrap();

    assert_eq!(std::fs::read(&artifact).unwrap(), b"BOOTSTRAP-GOOD");
    let _ = engine;
}

#[test]
fn engine_explicit_self_heal_api() {
    let _lock = guard();
    clear_integrity_policy();
    clear_restore_flag();

    let dir = confined_tempdir();
    let (artifact, good) = write_pair(dir.path(), "api.bin", b"API-GOOD", Some(b"API-BAD"));

    let engine = Engine::builder()
        .terminal(TerminalPolicy::ReturnError)
        .in_process(true)
        .build()
        .unwrap();

    let report = engine
        .self_heal(SelfHealConfig {
            known_good_path: good,
            artifact_path: Some(artifact.clone()),
            expected_digest: Some(seal_bytes(b"API-GOOD").expect("seal")),
            config_path: None,
            expected_config_digest: None,
            reexec_after_image_restore: false,
            restart_budget: 2,
            allowed_path_roots: Vec::new(),
        })
        .unwrap();
    assert!(report.image_restored);
    assert_eq!(std::fs::read(&artifact).unwrap(), b"API-GOOD");
}

#[test]
fn kdl_self_heal_parses_artifact_and_config() {
    let cfg = load_kdl_str(
        r#"
lovelacer {
    allowed_path_root "/opt/app"
    self_heal {
        known_good "/opt/app/known"
        artifact "/opt/app/art"
        config "/opt/app/cfg.kdl"
        reexec_after_restore #false
    }
}
"#,
    )
    .unwrap();
    assert_eq!(
        cfg.self_heal_known_good.as_deref(),
        Some(std::path::Path::new("/opt/app/known"))
    );
    assert_eq!(
        cfg.self_heal_artifact.as_deref(),
        Some(std::path::Path::new("/opt/app/art"))
    );
    assert_eq!(
        cfg.self_heal_config.as_deref(),
        Some(std::path::Path::new("/opt/app/cfg.kdl"))
    );
    assert!(!cfg.self_heal_reexec);
    assert_eq!(cfg.allowed_path_roots.len(), 1);
}

#[test]
fn self_checks_detect_corrupt_then_pass_after_heal() {
    let _lock = guard();
    clear_integrity_policy();
    clear_restore_flag();
    clear_fault_history();

    let dir = confined_tempdir();
    let (artifact, good) = write_pair(dir.path(), "chk.bin", b"CHECK-GOOD", Some(b"CHECK-BAD"));
    let digest = seal_bytes(b"CHECK-GOOD").expect("seal");

    let check_cfg = SelfCheckConfig {
        known_good_path: good.clone(),
        artifact_path: Some(artifact.clone()),
        expected_digest: Some(digest),
        config_path: None,
        expected_config_digest: None,
        require_nominal_mode: true,
    };

    let before = run_self_checks(check_cfg.clone()).unwrap();
    assert!(!before.all_ok);
    assert!(
        before
            .findings
            .iter()
            .any(|f| f.id == "self_image" && !f.ok)
    );

    let heal = run_self_heal(SelfHealConfig {
        known_good_path: good,
        artifact_path: Some(artifact.clone()),
        expected_digest: Some(digest),
        config_path: None,
        expected_config_digest: None,
        reexec_after_image_restore: false,
        restart_budget: 2,
        allowed_path_roots: Vec::new(),
    })
    .unwrap();
    assert!(heal.image_restored);

    let after = reset_and_self_check(check_cfg).unwrap();
    assert!(after.all_ok, "{after:?}");
    assert!(path_matches_digest(&artifact, digest).unwrap());
    assert_eq!(seal_bytes(b"CHECK-GOOD").expect("seal"), digest);
}

#[test]
fn self_health_monitors_fail_on_corrupt_image() {
    let _lock = guard();
    clear_self_health_monitors();
    clear_fault_history();

    let dir = confined_tempdir();
    let (artifact, good) = write_pair(dir.path(), "mon.bin", b"MON-GOOD", Some(b"MON-BAD"));

    install_self_health_monitors(SelfCheckConfig {
        known_good_path: good.clone(),
        artifact_path: Some(artifact.clone()),
        expected_digest: Some(seal_bytes(b"MON-GOOD").expect("seal")),
        config_path: None,
        expected_config_digest: None,
        require_nominal_mode: false,
    })
    .unwrap();

    let sweep = sweep_self_health();
    assert!(sweep.failed >= 1);
    assert!(
        sweep
            .failed_names
            .iter()
            .any(|n| n.contains("self_check.image"))
    );

    // Heal then reinstall monitors against restored image.
    clear_self_health_monitors();
    run_self_heal(SelfHealConfig {
        known_good_path: good.clone(),
        artifact_path: Some(artifact.clone()),
        expected_digest: Some(seal_bytes(b"MON-GOOD").expect("seal")),
        config_path: None,
        expected_config_digest: None,
        reexec_after_image_restore: false,
        restart_budget: 2,
        allowed_path_roots: Vec::new(),
    })
    .unwrap();

    install_self_health_monitors(SelfCheckConfig {
        known_good_path: good,
        artifact_path: Some(artifact),
        expected_digest: Some(seal_bytes(b"MON-GOOD").expect("seal")),
        config_path: None,
        expected_config_digest: None,
        require_nominal_mode: false,
    })
    .unwrap();
    let sweep_ok = sweep_self_health();
    assert_eq!(sweep_ok.failed, 0);
    clear_self_health_monitors();
}

#[test]
fn self_heal_from_env_and_seal_config() {
    let _lock = guard();
    clear_integrity_policy();
    clear_restore_flag();

    let dir = confined_tempdir();
    let (artifact, good) = write_pair(dir.path(), "env.bin", b"ENV-GOOD", Some(b"ENV-BAD"));
    let cfg_path = dir.path().join("env.kdl");
    let cfg_good = dir.path().join("env.kdl.known_good");
    let cfg_bytes = b"lovelacer { terminal \"return_error\" }\n";
    std::fs::write(&cfg_good, cfg_bytes).unwrap();
    std::fs::write(&cfg_path, b"BAD").unwrap();

    // SAFETY: serialized by SELF_HEAL_TEST_LOCK; only this test mutates these keys.
    unsafe {
        std::env::set_var(lovelacer::ENV_KNOWN_GOOD, &good);
        std::env::set_var(lovelacer::ENV_SELF_HEAL_REEXEC, "0");
        // Tempdir artifacts are outside the exe parent; opt into unrestricted
        // trusted-host mode for this fixture (explicit SelfHealConfig still
        // uses empty roots the same way).
        std::env::set_var(lovelacer::ENV_ALLOW_UNRESTRICTED_PATHS, "1");
    }
    let mut from_env = SelfHealConfig::from_env().unwrap();
    assert!(!from_env.reexec_after_image_restore);
    assert!(from_env.allowed_path_roots.is_empty());
    from_env.artifact_path = Some(artifact.clone());
    from_env.config_path = Some(cfg_path.clone());
    from_env.expected_digest = Some(seal_bytes(b"ENV-GOOD").expect("seal"));
    from_env = from_env.seal_config_digest().unwrap();
    // Sealing a corrupt config would seal the bad bytes; set expected explicitly.
    from_env.expected_config_digest = Some(seal_bytes(cfg_bytes).expect("seal"));

    let report = run_self_heal(from_env).unwrap();
    assert!(report.image_restored);
    assert_eq!(std::fs::read(&artifact).unwrap(), b"ENV-GOOD");
    assert_eq!(std::fs::read(&cfg_path).unwrap(), cfg_bytes);

    // SAFETY: same lock; restore process env after the from_env exercise.
    unsafe {
        std::env::remove_var(lovelacer::ENV_KNOWN_GOOD);
        std::env::remove_var(lovelacer::ENV_SELF_HEAL_REEXEC);
        std::env::remove_var(lovelacer::ENV_ALLOW_UNRESTRICTED_PATHS);
    }
}

#[test]
fn self_heal_missing_known_good_errors() {
    let _lock = guard();
    let dir = confined_tempdir();
    let missing = dir.path().join("nope.known_good");
    let artifact = dir.path().join("x.bin");
    std::fs::write(&artifact, b"x").unwrap();
    let err = run_self_heal(SelfHealConfig {
        known_good_path: missing,
        artifact_path: Some(artifact),
        expected_digest: Some(seal_bytes(b"x").expect("seal")),
        config_path: None,
        expected_config_digest: None,
        reexec_after_image_restore: false,
        restart_budget: 1,
        allowed_path_roots: Vec::new(),
    })
    .unwrap_err();
    assert!(err.to_string().contains("known-good"));
}

#[test]
fn self_heal_rejects_config_path_outside_roots_before_hash() {
    let _lock = guard();
    clear_integrity_policy();
    clear_restore_flag();

    let dir = confined_tempdir();
    let outside = confined_tempdir();
    let (artifact, good) = write_pair(dir.path(), "cfg_root.bin", b"ROOT-GOOD", Some(b"ROOT-BAD"));
    let escaped = outside.path().join("escaped.kdl");
    std::fs::write(&escaped, b"escaped-config").unwrap();
    let escaped_good = outside.path().join("escaped.kdl.known_good");
    std::fs::write(&escaped_good, b"escaped-good").unwrap();

    let err = run_self_heal(SelfHealConfig {
        known_good_path: good,
        artifact_path: Some(artifact),
        expected_digest: Some(seal_bytes(b"ROOT-GOOD").expect("seal")),
        config_path: Some(escaped),
        expected_config_digest: Some(seal_bytes(b"escaped-good").expect("seal")),
        reexec_after_image_restore: false,
        restart_budget: 1,
        allowed_path_roots: vec![dir.path().to_path_buf()],
    })
    .unwrap_err();
    let msg = err.to_string();
    assert!(
        msg.contains("escapes allowed_path_roots") || msg.contains("allowed_path"),
        "{msg}"
    );
}

#[test]
fn self_heal_records_unit_names_in_history_on_mismatch_check() {
    let _lock = guard();
    clear_fault_history();
    let dir = confined_tempdir();
    let (artifact, good) = write_pair(dir.path(), "hist.bin", b"H-GOOD", Some(b"H-BAD"));
    let _ = run_self_checks(SelfCheckConfig {
        known_good_path: good,
        artifact_path: Some(artifact),
        expected_digest: Some(seal_bytes(b"H-GOOD").expect("seal")),
        config_path: None,
        expected_config_digest: None,
        require_nominal_mode: false,
    })
    .unwrap();
    assert!(
        fault_history()
            .iter()
            .any(|r| r.unit == SELF_IMAGE_UNIT || r.unit == SELF_CONFIG_UNIT)
    );
}

#[test]
fn self_heal_reexec_loads_restored_image() {
    let _lock = guard();
    let fixture =
        std::path::PathBuf::from(env!("CARGO_BIN_EXE_lovelacer_self_heal_reexec_fixture"));
    assert!(
        fixture.is_file(),
        "missing reexec fixture at {}",
        fixture.display()
    );

    let dir = confined_tempdir();
    let run = dir.path().join("reexec_run");
    let known = dir.path().join("reexec_run.known_good");
    std::fs::copy(&fixture, &run).expect("copy run image");
    std::fs::copy(&fixture, &known).expect("copy known-good image");

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = std::fs::metadata(&run).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&run, perms).unwrap();
    }

    let output = std::process::Command::new(&run)
        .env(lovelacer::ENV_KNOWN_GOOD, &known)
        .env_remove("LOVELACER_REEXEC_PHASE")
        .output()
        .expect("spawn reexec fixture");

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "reexec fixture failed status={:?} stderr={stderr}",
        output.status.code()
    );
    assert!(
        stderr.contains("reexec-ok"),
        "expected reexec-ok marker, stderr={stderr}"
    );
    // Restored image must be a real executable again (not the tiny corrupt
    // stub). Exact bytes may differ after platform re-signing (macOS codesign).
    let run_len = std::fs::metadata(&run).unwrap().len();
    assert!(
        run_len > 64 * 1024,
        "restored image still looks corrupt/truncated run_len={run_len}"
    );
    let run_bytes = std::fs::read(&run).expect("read restored run image");
    let known_bytes = std::fs::read(&known).expect("read known-good after reexec");
    assert_eq!(
        run_bytes, known_bytes,
        "restored artifact and known-good must stay in digest lockstep after resign"
    );
}

/// Real-world path: restore + re-exec the supervisor, then keep restarting
/// flaky subprocess workers to success (Unix AUTH_FD / Windows named-pipe).
#[test]
fn self_heal_reexec_then_supervise_subprocesses() {
    let _lock = guard();
    let fixture =
        std::path::PathBuf::from(env!("CARGO_BIN_EXE_lovelacer_reexec_supervise_fixture"));
    assert!(
        fixture.is_file(),
        "missing reexec-supervise fixture at {}",
        fixture.display()
    );

    let dir = confined_tempdir();
    let run = dir.path().join("reexec_supervise_run");
    let known = dir.path().join("reexec_supervise_run.known_good");
    std::fs::copy(&fixture, &run).expect("copy run image");
    std::fs::copy(&fixture, &known).expect("copy known-good image");

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = std::fs::metadata(&run).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&run, perms).unwrap();
        let mut known_perms = std::fs::metadata(&known).unwrap().permissions();
        known_perms.set_mode(0o755);
        std::fs::set_permissions(&known, known_perms).unwrap();
    }

    let counter = std::env::temp_dir().join("lovelacer_fixture_reexec_supervise_fail_twice");
    let _ = std::fs::remove_file(&counter);

    let output = std::process::Command::new(&run)
        .env(lovelacer::ENV_KNOWN_GOOD, &known)
        .env_remove("LOVELACER_REEXEC_SUPERVISE_PHASE")
        .output()
        .expect("spawn reexec-supervise fixture");

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "reexec-supervise fixture failed status={:?} stderr={stderr}",
        output.status.code()
    );
    assert!(
        stderr.contains("reexec-supervise-ok"),
        "expected reexec-supervise-ok after heal+reexec+worker restarts, stderr={stderr}"
    );
    assert!(
        stderr.contains("restarts=2"),
        "expected two worker restarts after reexec, stderr={stderr}"
    );
    let run_len = std::fs::metadata(&run).unwrap().len();
    assert!(
        run_len > 64 * 1024,
        "restored image still looks corrupt/truncated run_len={run_len}"
    );
}

#[test]
fn unpinned_self_check_matches_running_image() {
    let _g = guard();
    cache_running_image_digest();
    let dir = confined_tempdir();
    let exe = std::env::current_exe().unwrap();
    let known = dir.path().join("running.known_good");
    std::fs::copy(&exe, &known).unwrap();
    let report = run_self_checks(SelfCheckConfig {
        known_good_path: known,
        artifact_path: None,
        expected_digest: None,
        config_path: None,
        expected_config_digest: None,
        require_nominal_mode: false,
    })
    .unwrap();
    assert!(
        report.all_ok,
        "unpinned self-check must accept a known-good copy of the running image: {report:?}"
    );
}
