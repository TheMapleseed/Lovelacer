//! `#[lovelacer::unit]` registration tests.
#![allow(missing_docs)]

use lovelacer::{Engine, TerminalPolicy};

#[lovelacer::unit]
fn macro_ok() -> Result<(), String> {
    Ok(())
}

#[lovelacer::unit(name = "renamed_unit")]
fn other_name() -> Result<(), String> {
    Ok(())
}

#[test]
fn macro_registers_inventory_units() {
    let names = lovelacer::discover_units();
    assert!(names.contains(&"macro_ok"));
    assert!(names.contains(&"renamed_unit"));

    let engine = Engine::builder()
        .in_process(true)
        .terminal(TerminalPolicy::ReturnError)
        .build()
        .unwrap();

    engine.run_unit("macro_ok").unwrap();
    engine.run_unit("renamed_unit").unwrap();
}
