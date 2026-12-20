//! Integration fixture: corrupt on-disk self-image, restore, then re-exec.
//!
//! Protocol (driven by `tests/self_heal.rs`):
//! 1. First entry — corrupt `current_exe` on disk, restore from
//!    `LOVELACER_KNOWN_GOOD`, set `LOVELACER_REEXEC_PHASE=done`, re-exec.
//! 2. Second entry — print `reexec-ok` and exit 0.

use lovelacer::{SelfHealConfig, run_self_heal};
use std::path::PathBuf;

const PHASE_ENV: &str = "LOVELACER_REEXEC_PHASE";
const PHASE_DONE: &str = "done";

fn main() {
    lovelacer::cache_running_image_digest();
    if std::env::var(PHASE_ENV).as_deref() == Ok(PHASE_DONE) {
        eprintln!("reexec-ok");
        // SAFETY: fixture exit codes are part of the test contract.
        #[allow(clippy::exit)]
        std::process::exit(0);
    }

    let known = match std::env::var(lovelacer::ENV_KNOWN_GOOD) {
        Ok(path) if !path.is_empty() => PathBuf::from(path),
        _ => {
            eprintln!("self_heal_reexec_fixture: missing LOVELACER_KNOWN_GOOD");
            #[allow(clippy::exit)]
            std::process::exit(2);
        }
    };

    let exe = match std::env::current_exe() {
        Ok(path) => path,
        Err(err) => {
            eprintln!("self_heal_reexec_fixture: current_exe: {err}");
            #[allow(clippy::exit)]
            std::process::exit(3);
        }
    };

    // Corrupt the on-disk image while this process still runs from memory.
    // Prefer replace-via-temp so platforms that reject in-place writes to a
    // running image (ETXTBSY) still exercise restore + re-exec.
    let corrupt_tmp = exe.with_extension("corrupt_tmp");
    if let Err(err) = std::fs::write(&corrupt_tmp, b"CORRUPTED_NOT_EXECUTABLE_BYTES!!!!") {
        eprintln!("self_heal_reexec_fixture: corrupt write: {err}");
        #[allow(clippy::exit)]
        std::process::exit(4);
    }
    if let Err(err) = std::fs::rename(&corrupt_tmp, &exe) {
        let _ = std::fs::remove_file(&corrupt_tmp);
        eprintln!("self_heal_reexec_fixture: corrupt replace: {err}");
        #[allow(clippy::exit)]
        std::process::exit(4);
    }

    // SAFETY: fixture-only env handshake; parent test owns the process tree.
    unsafe {
        std::env::set_var(PHASE_ENV, PHASE_DONE);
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
            eprintln!("self_heal_reexec_fixture: unexpected return {report:?}");
            #[allow(clippy::exit)]
            std::process::exit(5);
        }
        Err(err) => {
            eprintln!("self_heal_reexec_fixture: self-heal failed: {err}");
            #[allow(clippy::exit)]
            std::process::exit(6);
        }
    }
}
