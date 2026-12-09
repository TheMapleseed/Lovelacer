//! E1–E2 / E4 active; E3 / E5 ignored scaffolds.

use lovelacer::{StrategyKind, TerminalPolicy, load_kdl_str};

#[test]
fn e1_rust_builder_api() {
    let engine = lovelacer::Engine::builder()
        .strategy(StrategyKind::SubprocessSupervisor)
        .in_process(true)
        .terminal(TerminalPolicy::ReturnError)
        .build();
    assert!(engine.is_ok());
}

#[test]
fn e4_kdl_config_parse() {
    let cfg = load_kdl_str(
        r#"
lovelacer {
    strategy "contracts_recovery"
    restart_budget 2
    terminal "degrade"
}
"#,
    )
    .unwrap();
    assert_eq!(cfg.strategy, StrategyKind::ContractsRecovery);
    assert_eq!(cfg.terminal, TerminalPolicy::Degrade);
}

#[test]
fn e2_c_header_present() {
    let header = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../include/lovelacer.h");
    assert!(
        header.exists(),
        "missing C header at {}",
        header.display()
    );
}

#[test]
#[ignore = "Ada featureset E3: Ada binding not implemented"]
fn e3_ada_binding() {
    panic!("implement Ada thick/thin binding");
}

#[test]
#[ignore = "Ada featureset E5: full C/Ada example apps not implemented"]
fn e5_full_host_examples() {
    panic!("implement feature-complete C/Ada example apps");
}
