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
    in_process #true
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
    assert!(cfg.in_process);
    assert_eq!(cfg.restart_window.as_millis(), 1000);
    assert_eq!(cfg.restart_window_max, 2);
    assert_eq!(cfg.hang_timeout.as_millis(), 250);
    assert_eq!(cfg.kill_grace.as_millis(), 75);
    assert!(cfg.allowed_path_roots.is_empty());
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
