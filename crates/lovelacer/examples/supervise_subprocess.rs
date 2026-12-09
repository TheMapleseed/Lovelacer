//! Example: true subprocess isolation (re-exec of this binary).

use lovelacer::{Engine, TerminalPolicy, register_unit};
use std::sync::atomic::{AtomicU32, Ordering};

static ATTEMPTS: AtomicU32 = AtomicU32::new(0);

fn flaky_unit() -> Result<(), String> {
    // Each subprocess starts with a fresh address space, so use a file counter.
    let path = std::env::temp_dir().join("lovelacer_subprocess_attempts");
    let n = std::fs::read_to_string(&path)
        .ok()
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(0);
    let _ = std::fs::write(&path, (n + 1).to_string());
    ATTEMPTS.store(n + 1, Ordering::SeqCst);
    if n < 2 {
        Err(format!("simulated fault on attempt {n}"))
    } else {
        let _ = std::fs::remove_file(&path);
        Ok(())
    }
}

fn main() -> lovelacer::Result<()> {
    register_unit("flaky_sub", flaky_unit);
    Engine::enter_worker_if_needed();

    let counter = std::env::temp_dir().join("lovelacer_subprocess_attempts");
    let _ = std::fs::remove_file(&counter);

    let engine = Engine::builder()
        .in_process(false)
        .restart_budget(5)
        .terminal(TerminalPolicy::ReturnError)
        .backoff(std::time::Duration::from_millis(10))
        .build()?;

    let outcome = engine.run_unit("flaky_sub")?;
    println!("subprocess recovered: {outcome:?}");
    Ok(())
}
