//! E1–E5 host surface coverage (Rust + C only).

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
fn e3_c_abi_extended_surface() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let header = std::fs::read_to_string(root.join("include/lovelacer.h")).unwrap();
    for symbol in [
        "lovelacer_self_heal",
        "lovelacer_self_heal_ex",
        "lovelacer_self_check",
        "lovelacer_current_mode",
        "lovelacer_request_mode",
        "lovelacer_reset_mode",
        "lovelacer_image_was_restored",
    ] {
        assert!(header.contains(symbol), "C header missing symbol {symbol}");
    }
    let ffi = std::fs::read_to_string(root.join("crates/lovelacer-ffi/src/lib.rs")).unwrap();
    assert!(ffi.contains("lovelacer_self_heal_ex"));
    assert!(ffi.contains("lovelacer_request_mode"));
}

#[test]
fn e5_c_host_examples() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    assert!(root.join("examples/c_host/main.c").exists());
    assert!(root.join("examples/c_smoke/main.c").exists());
    assert!(
        !root.join("examples/ada_host").exists(),
        "Ada host example must not ship; Lovelacer is Rust + C only"
    );
    assert!(
        !root.join("bindings").exists(),
        "language bindings tree must not ship; use include/lovelacer.h + lovelacer-ffi"
    );
    let c_host = std::fs::read_to_string(root.join("examples/c_host/main.c")).unwrap();
    assert!(c_host.contains("c_flaky"));
    assert!(c_host.contains("lovelacer_run_unit"));
}
