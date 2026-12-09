//! Example: successful supervised unit under default-like config (in-process).

use lovelacer::{Engine, TerminalPolicy, register_unit};

fn healthy_unit() -> Result<(), String> {
    Ok(())
}

fn main() -> lovelacer::Result<()> {
    // Workers re-enter main; register before the worker gate.
    register_unit("healthy", healthy_unit);
    Engine::enter_worker_if_needed();

    let engine = Engine::builder()
        .in_process(true)
        .restart_budget(3)
        .terminal(TerminalPolicy::ReturnError)
        .build()?;

    let outcome = engine.run_unit("healthy")?;
    println!("outcome: {outcome:?}");
    Ok(())
}
