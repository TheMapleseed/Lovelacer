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
}
"#,
    )
    .expect("parse");
    assert_eq!(cfg.strategy, StrategyKind::SubprocessSupervisor);
    assert_eq!(cfg.restart_budget, 5);
    assert_eq!(cfg.terminal, TerminalPolicy::ReturnError);
    assert_eq!(cfg.backoff.as_millis(), 10);
    assert!(cfg.in_process);
}

#[test]
fn defaults_when_empty_doc() {
    let cfg = load_kdl_str("").expect("parse empty");
    assert_eq!(cfg.strategy, StrategyKind::SubprocessSupervisor);
    assert_eq!(cfg.restart_budget, 3);
    assert_eq!(cfg.terminal, TerminalPolicy::AbortProcess);
}

#[test]
fn stubs_rejected_by_engine() {
    let result = lovelacer::Engine::builder()
        .strategy(StrategyKind::ContractsRecovery)
        .build();
    assert!(
        matches!(result, Err(lovelacer::Error::StrategyUnavailable(_))),
        "expected stub error, got success"
    );
}
