//! Worker fixture binary for automated subprocess supervision tests.

use lovelacer::{Engine, register_unit};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};

fn counter_path(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("lovelacer_fixture_{name}"))
}

fn bump(name: &str) -> u32 {
    let path = counter_path(name);
    let n = std::fs::read_to_string(&path)
        .ok()
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(0);
    let _ = std::fs::write(&path, (n + 1).to_string());
    n
}

fn always_ok() -> Result<(), String> {
    Ok(())
}

fn fail_twice() -> Result<(), String> {
    let n = bump("fail_twice");
    if n < 2 {
        Err(format!("fixture soft fault {n}"))
    } else {
        let _ = std::fs::remove_file(counter_path("fail_twice"));
        Ok(())
    }
}

fn abort_once() -> Result<(), String> {
    let n = bump("abort_once");
    if n == 0 {
        // Hard crash visible to the supervisor as abnormal death.
        std::process::abort();
    }
    let _ = std::fs::remove_file(counter_path("abort_once"));
    Ok(())
}

fn hang_once() -> Result<(), String> {
    let n = bump("hang_once");
    if n == 0 {
        // Wedged worker: supervisor hang_timeout must force-kill + restart.
        loop {
            std::thread::park();
        }
    }
    let _ = std::fs::remove_file(counter_path("hang_once"));
    Ok(())
}

static _KEEP: AtomicU32 = AtomicU32::new(0);

fn main() {
    let _ = _KEEP.fetch_add(1, Ordering::SeqCst);
    register_unit("always_ok", always_ok);
    register_unit("fail_twice", fail_twice);
    register_unit("abort_once", abort_once);
    register_unit("hang_once", hang_once);
    Engine::enter_worker_if_needed();
    eprintln!("lovelacer_subprocess_fixture: supervisor mode (no worker env)");
}
