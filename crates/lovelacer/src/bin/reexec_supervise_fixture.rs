//! Real-world fixture: self-heal + re-exec, then keep supervising workers.
//!
//! Protocol (driven by `tests/self_heal.rs`):
//! 1. First entry — corrupt `current_exe` on disk, restore from
//!    `LOVELACER_KNOWN_GOOD`, set phase env, re-exec into the healed image.
//! 2. Second entry — run as subprocess supervisor: spawn this same binary as
//!    workers, restart a flaky unit to success, print `reexec-supervise-ok`.
//!
//! Worker children of phase 2 hit `Engine::enter_worker_if_needed` and exit
//! after one unit run (AUTH_FD / Windows named-pipe auth).

use lovelacer::{Engine, RunOutcome, SelfHealConfig, TerminalPolicy, register_unit, run_self_heal};
use std::path::PathBuf;
use std::time::Duration;

const PHASE_ENV: &str = "LOVELACER_REEXEC_SUPERVISE_PHASE";
const PHASE_SUPERVISE: &str = "supervise";
const UNIT: &str = "reexec_supervise_fail_twice";
const COUNTER: &str = "reexec_supervise_fail_twice";

fn counter_path() -> PathBuf {
    std::env::temp_dir().join(format!("lovelacer_fixture_{COUNTER}"))
}

fn bump_counter() -> u32 {
    let path = counter_path();
    let n = std::fs::read_to_string(&path)
        .ok()
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(0);
    let _ = std::fs::write(&path, (n + 1).to_string());
    n
}

fn reexec_supervise_fail_twice() -> Result<(), String> {
    let n = bump_counter();
    if n < 2 {
        Err(format!("reexec-supervise soft fault {n}"))
    } else {
        let _ = std::fs::remove_file(counter_path());
        Ok(())
    }
}

fn corrupt_current_exe(exe: &std::path::Path) -> Result<(), String> {
    let corrupt_tmp = exe.with_extension("corrupt_tmp");
    std::fs::write(&corrupt_tmp, b"CORRUPTED_NOT_EXECUTABLE_BYTES!!!!")
        .map_err(|err| format!("corrupt write: {err}"))?;
    if let Err(err) = std::fs::rename(&corrupt_tmp, exe) {
        let _ = std::fs::remove_file(&corrupt_tmp);
        return Err(format!("corrupt replace: {err}"));
    }
    Ok(())
}

fn supervise_after_reexec() -> i32 {
    let exe = match std::env::current_exe() {
        Ok(path) => path,
        Err(err) => {
            eprintln!("reexec_supervise_fixture: current_exe: {err}");
            return 3;
        }
    };
    let _ = std::fs::remove_file(counter_path());

    // Temp-dir fixtures may sit under broadly writable ancestors; this harness
    // opts into unrestricted roots explicitly (trusted test host only).
    let engine = match Engine::builder()
        .worker_exe(exe)
        .allow_unrestricted_paths(true)
        .restart_budget(5)
        .terminal(TerminalPolicy::ReturnError)
        .backoff(Duration::from_millis(5))
        .build()
    {
        Ok(engine) => engine,
        Err(err) => {
            eprintln!("reexec_supervise_fixture: engine build: {err}");
            return 7;
        }
    };

    match engine.run_unit(UNIT) {
        Ok(RunOutcome::Success { restarts }) if restarts == 2 => {
            eprintln!("reexec-supervise-ok restarts={restarts}");
            0
        }
        Ok(other) => {
            eprintln!("reexec_supervise_fixture: unexpected outcome {other:?}");
            8
        }
        Err(err) => {
            eprintln!("reexec_supervise_fixture: run_unit: {err}");
            9
        }
    }
}

fn main() {
    lovelacer::cache_running_image_digest();
    register_unit(UNIT, reexec_supervise_fail_twice);
    // Worker children (post-reexec supervision) authenticate and run one unit.
    Engine::enter_worker_if_needed();

    if std::env::var(PHASE_ENV).as_deref() == Ok(PHASE_SUPERVISE) {
        let code = supervise_after_reexec();
        #[allow(clippy::exit)]
        std::process::exit(code);
    }

    let known = match std::env::var(lovelacer::ENV_KNOWN_GOOD) {
        Ok(path) if !path.is_empty() => PathBuf::from(path),
        _ => {
            eprintln!("reexec_supervise_fixture: missing LOVELACER_KNOWN_GOOD");
            #[allow(clippy::exit)]
            std::process::exit(2);
        }
    };

    let exe = match std::env::current_exe() {
        Ok(path) => path,
        Err(err) => {
            eprintln!("reexec_supervise_fixture: current_exe: {err}");
            #[allow(clippy::exit)]
            std::process::exit(3);
        }
    };

    if let Err(err) = corrupt_current_exe(&exe) {
        eprintln!("reexec_supervise_fixture: {err}");
        #[allow(clippy::exit)]
        std::process::exit(4);
    }

    // SAFETY: fixture-only env handshake; parent test owns the process tree.
    // Survives Unix `exec` and Windows spawn+exit reexec handoff.
    unsafe {
        std::env::set_var(PHASE_ENV, PHASE_SUPERVISE);
    }

    match run_self_heal(SelfHealConfig {
        known_good_path: known,
        artifact_path: Some(exe),
        expected_digest: None,
        config_path: None,
        expected_config_digest: None,
        reexec_after_image_restore: true,
        restart_budget: 2,
        allowed_path_roots: Vec::new(),
    }) {
        Ok(report) => {
            eprintln!("reexec_supervise_fixture: unexpected return {report:?}");
            #[allow(clippy::exit)]
            std::process::exit(5);
        }
        Err(err) => {
            eprintln!("reexec_supervise_fixture: self-heal failed: {err}");
            #[allow(clippy::exit)]
            std::process::exit(6);
        }
    }
}
