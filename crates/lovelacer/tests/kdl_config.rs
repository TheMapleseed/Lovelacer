//! KDL configuration tests.
#![allow(missing_docs)]

use lovelacer::{StrategyKind, TerminalPolicy, load_kdl_str};

#[test]
fn parses_nested_lovelacer_block() {
    let cfg = load_kdl_str(
        r#"
lovelacer {
    strategy "subprocess_supervisor"
    restart_budget 5
    terminal "return_error"
    backoff_ms 10
    in_process #false
    restart_window_ms 1000
    restart_window_max 2
    hang_timeout_ms 250
    kill_grace_ms 75
}
"#,
    )
    .expect("parse");
    assert_eq!(cfg.strategy, StrategyKind::SubprocessSupervisor);
    assert_eq!(cfg.restart_budget, 5);
    assert_eq!(cfg.terminal, TerminalPolicy::ReturnError);
    assert_eq!(cfg.backoff.as_millis(), 10);
    assert!(!cfg.in_process);
    assert_eq!(cfg.restart_window.as_millis(), 1000);
    assert_eq!(cfg.restart_window_max, 2);
    assert_eq!(cfg.hang_timeout.as_millis(), 250);
    assert_eq!(cfg.kill_grace.as_millis(), 75);
    // KDL never opts into unrestricted; empty roots fill exe-parent defaults.
    assert!(!cfg.allow_unrestricted_paths);
    assert!(!cfg.allowed_path_roots.is_empty());
}

#[test]
fn parses_allowed_path_roots() {
    let cfg = load_kdl_str(
        r#"
lovelacer {
    allowed_path_root "/opt/app"
    allowed_path_root "/var/lib/lovelacer"
}
"#,
    )
    .expect("parse");
    assert_eq!(cfg.allowed_path_roots.len(), 2);
    assert_eq!(cfg.allowed_path_roots[0].to_string_lossy(), "/opt/app");
    assert_eq!(
        cfg.allowed_path_roots[1].to_string_lossy(),
        "/var/lib/lovelacer"
    );
}

#[test]
fn rejects_relative_allowed_path_root() {
    let err = load_kdl_str(
        r#"
lovelacer {
    allowed_path_root "relative/root"
}
"#,
    )
    .expect_err("relative root must fail");
    let msg = err.to_string();
    assert!(
        msg.contains("absolute"),
        "expected absolute-path error, got {msg}"
    );
}

#[test]
fn rejects_filesystem_root_allowed_path_root() {
    let err = load_kdl_str(
        r#"
lovelacer {
    allowed_path_root "/"
}
"#,
    )
    .expect_err("filesystem root must fail");
    let msg = err.to_string();
    assert!(
        msg.contains("filesystem root") || msg.contains("confine"),
        "expected confining-root error, got {msg}"
    );
}

#[test]
fn rejects_world_writable_allowed_path_root() {
    let tmp = std::env::temp_dir();
    let tmp = tmp.to_string_lossy();
    // Only assert when the host temp dir exists and is world-writable (Unix).
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let meta = std::fs::metadata(tmp.as_ref()).expect("temp dir");
        if meta.permissions().mode() & 0o002 == 0 {
            return;
        }
        let doc = format!("lovelacer {{\n    allowed_path_root \"{tmp}\"\n}}\n");
        let err = load_kdl_str(&doc).expect_err("world-writable root must fail");
        let msg = err.to_string();
        assert!(
            msg.contains("world-writable"),
            "expected world-writable rejection, got {msg}"
        );
    }
    #[cfg(not(unix))]
    {
        let _ = tmp;
    }
}

#[test]
fn rejects_root_under_world_writable_ancestor() {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let tmp = std::env::temp_dir();
        let meta = std::fs::metadata(&tmp).expect("temp dir");
        if meta.permissions().mode() & 0o002 == 0 {
            return;
        }
        let nested = tmp.join("lovelacer_evil_root");
        let _ = std::fs::remove_dir_all(&nested);
        std::fs::create_dir_all(&nested).expect("mkdir");
        let mut perms = std::fs::metadata(&nested).unwrap().permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&nested, perms).unwrap();
        let nested_s = nested.to_string_lossy();
        let doc = format!("lovelacer {{\n    allowed_path_root \"{nested_s}\"\n}}\n");
        let err = load_kdl_str(&doc).expect_err("subdir of world-writable must fail");
        let msg = err.to_string();
        let _ = std::fs::remove_dir_all(&nested);
        assert!(
            msg.contains("world-writable"),
            "expected ancestor world-writable rejection, got {msg}"
        );
    }
}

#[test]
fn rejects_deep_root_under_world_writable_ancestor() {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let tmp = std::env::temp_dir();
        let meta = std::fs::metadata(&tmp).expect("temp dir");
        if meta.permissions().mode() & 0o002 == 0 {
            return;
        }
        let mut nested = tmp.join("lovelacer_deep_evil_root");
        let _ = std::fs::remove_dir_all(&nested);
        let mut depth = 0u32;
        while depth < 70 {
            nested.push(format!("d{depth}"));
            depth = depth.saturating_add(1);
        }
        std::fs::create_dir_all(&nested).expect("mkdir deep");
        let mut walk = nested.clone();
        let mut chmod_steps = 0u32;
        while chmod_steps < 80 {
            chmod_steps = chmod_steps.saturating_add(1);
            if walk == tmp || !walk.starts_with(&tmp) {
                break;
            }
            let mut perms = std::fs::metadata(&walk).unwrap().permissions();
            perms.set_mode(0o755);
            std::fs::set_permissions(&walk, perms).unwrap();
            let Some(parent) = walk.parent() else {
                break;
            };
            walk = parent.to_path_buf();
        }
        let nested_s = nested.to_string_lossy();
        let doc = format!("lovelacer {{\n    allowed_path_root \"{nested_s}\"\n}}\n");
        let err = load_kdl_str(&doc).expect_err("deep subdir of world-writable must fail");
        let msg = err.to_string();
        let _ = std::fs::remove_dir_all(tmp.join("lovelacer_deep_evil_root"));
        assert!(
            msg.contains("world-writable"),
            "expected deep ancestor world-writable rejection, got {msg}"
        );
    }
}

#[test]
fn kdl_rejects_in_process_true() {
    let err = load_kdl_str(
        r#"
lovelacer {
    in_process #true
}
"#,
    )
    .expect_err("in_process true must fail");
    let msg = err.to_string();
    assert!(
        msg.contains("not permitted in KDL"),
        "expected in-band isolation rejection, got {msg}"
    );
}

#[test]
fn kdl_self_heal_defaults_path_roots() {
    let cfg = load_kdl_str(
        r#"
lovelacer {
    self_heal "/opt/app/lovelacer.known_good"
}
"#,
    )
    .expect("parse");
    assert!(
        !cfg.allowed_path_roots.is_empty(),
        "self_heal without roots should default-confine"
    );
    assert!(!cfg.allow_unrestricted_paths);
}

#[test]
fn kdl_rejects_allow_unrestricted_paths() {
    let err = load_kdl_str(
        r#"
lovelacer {
    allow_unrestricted_paths #true
    self_heal "/tmp/known"
}
"#,
    )
    .expect_err("in-band unrestricted must fail");
    let msg = err.to_string();
    assert!(
        msg.contains("not permitted in KDL"),
        "expected in-band bypass rejection, got {msg}"
    );
}

#[test]
fn defaults_when_empty_doc() {
    let cfg = load_kdl_str("").expect("parse empty");
    assert_eq!(cfg.strategy, StrategyKind::SubprocessSupervisor);
    assert_eq!(cfg.restart_budget, 3);
    assert_eq!(cfg.terminal, TerminalPolicy::AbortProcess);
}

#[test]
fn all_strategies_build() {
    for kind in [
        StrategyKind::SubprocessSupervisor,
        StrategyKind::ContractsRecovery,
        StrategyKind::CheckpointRollback,
        StrategyKind::BinaryIntegrity,
    ] {
        let engine = lovelacer::Engine::builder()
            .strategy(kind)
            .terminal(TerminalPolicy::ReturnError)
            .in_process(true)
            .build();
        assert!(engine.is_ok(), "strategy {kind:?} should build");
    }
}

#[test]
fn builder_honors_explicit_unrestricted_false() {
    let engine = lovelacer::Engine::builder()
        .terminal(TerminalPolicy::ReturnError)
        .in_process(true)
        .allow_unrestricted_paths(false)
        .build()
        .expect("build");
    assert!(
        !engine.config().allow_unrestricted_paths,
        "explicit false must not be flipped to unrestricted"
    );
    assert!(
        !engine.config().allowed_path_roots.is_empty(),
        "explicit false with empty roots must fill confining defaults"
    );
}

#[test]
fn builder_worker_exe_derives_confining_roots() {
    let fixture = std::path::PathBuf::from(env!("CARGO_BIN_EXE_lovelacer_subprocess_fixture"));
    let engine = lovelacer::Engine::builder()
        .worker_exe(fixture)
        .terminal(TerminalPolicy::ReturnError)
        .restart_budget(1)
        .build()
        .expect("build with worker_exe should derive roots");
    assert!(
        !engine.config().allow_unrestricted_paths,
        "worker_exe without explicit unrestricted must confine"
    );
    assert!(
        !engine.config().allowed_path_roots.is_empty(),
        "expected derived confining roots"
    );
}
