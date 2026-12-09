//! Example: flaky unit that succeeds after restarts (in-process).

use lovelacer::{Engine, TerminalPolicy, register_unit};
use std::sync::atomic::{AtomicU32, Ordering};

static ATTEMPTS: AtomicU32 = AtomicU32::new(0);

fn flaky_unit() -> Result<(), String> {
    let n = ATTEMPTS.fetch_add(1, Ordering::SeqCst);
    if n < 2 {
        Err(format!("simulated fault on attempt {n}"))
    } else {
        Ok(())
    }
}

fn main() -> lovelacer::Result<()> {
    register_unit("flaky", flaky_unit);
    Engine::enter_worker_if_needed();

    let engine = Engine::builder()
        .in_process(true)
        .restart_budget(3)
        .terminal(TerminalPolicy::ReturnError)
        .backoff(std::time::Duration::from_millis(1))
        .build()?;

    let outcome = engine.run_unit("flaky")?;
    println!("recovered: {outcome:?}");
    Ok(())
}
