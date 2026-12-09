//! E1–E5 host surface coverage.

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
    assert_eq!(cfg.restart_budget, 2);
}

#[test]
fn e2_c_header_present() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let header = root.join("include/lovelacer.h");
    assert!(header.exists(), "missing C header at {}", header.display());
    let body = std::fs::read_to_string(&header).unwrap();
    assert!(body.contains("lovelacer_engine_new"));
    assert!(body.contains("lovelacer_run_unit"));
    assert!(root.join("crates/lovelacer-ffi/src/lib.rs").exists());
}

#[test]
fn e3_ada_binding() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    assert!(root.join("bindings/ada/lovelacer.ads").exists());
    assert!(root.join("bindings/ada/lovelacer_thick.ads").exists());
    assert!(root.join("bindings/ada/lovelacer_thick.adb").exists());
    let thin = std::fs::read_to_string(root.join("bindings/ada/lovelacer.ads")).unwrap();
    assert!(thin.contains("lovelacer_engine_new"));
    assert!(thin.contains("Run_Unit"));
}

#[test]
fn e5_full_host_examples() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    assert!(root.join("examples/c_host/main.c").exists());
    assert!(root.join("examples/c_smoke/main.c").exists());
    assert!(root.join("examples/ada_host/main.adb").exists());
    let c_host = std::fs::read_to_string(root.join("examples/c_host/main.c")).unwrap();
    assert!(c_host.contains("c_flaky"));
    assert!(c_host.contains("lovelacer_run_unit"));
}
