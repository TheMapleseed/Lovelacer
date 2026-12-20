//! Automated subprocess supervision tests using the fixture binary.
#![allow(missing_docs)]
#![allow(clippy::expect_used)]
#![allow(clippy::unwrap_used)]

use lovelacer::{Engine, RunOutcome, TerminalPolicy};
use std::path::PathBuf;
use std::time::Duration;

fn fixture_exe() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_lovelacer_subprocess_fixture"))
}

fn reset_counter(name: &str) {
    let path = std::env::temp_dir().join(format!("lovelacer_fixture_{name}"));
    let _ = std::fs::remove_file(path);
}

#[test]
fn subprocess_success() {
    reset_counter("always_ok");
    let engine = Engine::builder()
        .worker_exe(fixture_exe())
        .restart_budget(1)
        .terminal(TerminalPolicy::ReturnError)
        .backoff(Duration::ZERO)
        .build()
        .unwrap();
    let outcome = engine.run_unit("always_ok").unwrap();
    assert_eq!(outcome, RunOutcome::Success { restarts: 0 });
}

#[test]
fn subprocess_soft_fault_recovers() {
    reset_counter("fail_twice");
    let engine = Engine::builder()
        .worker_exe(fixture_exe())
        .restart_budget(5)
        .terminal(TerminalPolicy::ReturnError)
        .backoff(Duration::from_millis(5))
        .build()
        .unwrap();
    let outcome = engine.run_unit("fail_twice").unwrap();
    assert_eq!(outcome, RunOutcome::Success { restarts: 2 });
}

#[test]
fn subprocess_abort_recovers() {
    reset_counter("abort_once");
    let engine = Engine::builder()
        .worker_exe(fixture_exe())
        .restart_budget(3)
        .terminal(TerminalPolicy::ReturnError)
        .backoff(Duration::from_millis(5))
        .build()
        .unwrap();
    let outcome = engine.run_unit("abort_once").unwrap();
    assert_eq!(outcome, RunOutcome::Success { restarts: 1 });
}

#[test]
fn subprocess_hang_force_kill_recovers() {
    reset_counter("hang_once");
    let engine = Engine::builder()
        .worker_exe(fixture_exe())
        .restart_budget(2)
        .terminal(TerminalPolicy::ReturnError)
        .backoff(Duration::from_millis(5))
        .hang_timeout(Duration::from_millis(150))
        .kill_grace(Duration::from_millis(50))
        .build()
        .unwrap();
    let outcome = engine.run_unit("hang_once").unwrap();
    assert_eq!(outcome, RunOutcome::Success { restarts: 1 });
}

#[test]
fn subprocess_large_fault_message_does_not_deadlock() {
    reset_counter("large_fault_once");
    let engine = Engine::builder()
        .worker_exe(fixture_exe())
        .restart_budget(3)
        .terminal(TerminalPolicy::ReturnError)
        .backoff(Duration::from_millis(5))
        .hang_timeout(Duration::from_secs(5))
        .build()
        .unwrap();
    let outcome = engine.run_unit("large_fault_once").unwrap();
    assert_eq!(outcome, RunOutcome::Success { restarts: 1 });
}

#[test]
fn subprocess_fork_exit_does_not_stall_ipc() {
    reset_counter("fork_exit_once");
    reset_counter("fork_exit_child");
    let engine = Engine::builder()
        .worker_exe(fixture_exe())
        .restart_budget(1)
        .terminal(TerminalPolicy::ReturnError)
        .backoff(Duration::ZERO)
        .hang_timeout(Duration::from_secs(2))
        .kill_grace(Duration::from_millis(50))
        .build()
        .unwrap();
    let started = std::time::Instant::now();
    let outcome = engine.run_unit("fork_exit_once").unwrap();
    assert_eq!(outcome, RunOutcome::Success { restarts: 0 });
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "supervisor stalled after worker exit with a live descendant"
    );
    let pid = read_fixture_pid("fork_exit_child");
    let alive = pid_is_alive(&pid);
    let _ = std::fs::remove_file(std::env::temp_dir().join("lovelacer_fixture_fork_exit_child"));
    assert!(!alive, "worker exit left descendant pid {pid} running");
}

#[cfg(unix)]
#[test]
fn subprocess_setsid_descendant_does_not_stall_ipc() {
    reset_counter("setsid_exit_once");
    reset_counter("setsid_exit_child");
    let engine = Engine::builder()
        .worker_exe(fixture_exe())
        .restart_budget(1)
        .terminal(TerminalPolicy::ReturnError)
        .backoff(Duration::ZERO)
        .hang_timeout(Duration::from_secs(2))
        .kill_grace(Duration::from_millis(50))
        .build()
        .unwrap();
    let started = std::time::Instant::now();
    let outcome = engine.run_unit("setsid_exit_once").unwrap();
    assert_eq!(outcome, RunOutcome::Success { restarts: 0 });
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "supervisor stalled on a setsid descendant holding IPC"
    );
    let pid = read_fixture_pid("setsid_exit_child");
    let alive = pid_is_alive(&pid);
    if alive {
        let _ = std::process::Command::new("/bin/kill")
            .args(["-9", &pid])
            .stderr(std::process::Stdio::null())
            .status();
    }
    let _ = std::fs::remove_file(std::env::temp_dir().join("lovelacer_fixture_setsid_exit_child"));
    assert!(
        !alive,
        "setsid descendant pid {pid} survived unit completion"
    );
}

#[cfg(unix)]
#[test]
fn subprocess_setsid_unset_token_descendant_is_reaped() {
    reset_counter("setsid_unset_token_once");
    reset_counter("setsid_unset_token_child");
    let engine = Engine::builder()
        .worker_exe(fixture_exe())
        .restart_budget(1)
        .terminal(TerminalPolicy::ReturnError)
        .backoff(Duration::ZERO)
        .hang_timeout(Duration::from_secs(2))
        .kill_grace(Duration::from_millis(50))
        .build()
        .unwrap();
    let outcome = engine.run_unit("setsid_unset_token_once").unwrap();
    assert_eq!(outcome, RunOutcome::Success { restarts: 0 });
    let pid = read_fixture_pid("setsid_unset_token_child");
    let alive = pid_is_alive(&pid);
    if alive {
        let _ = std::process::Command::new("/bin/kill")
            .args(["-9", &pid])
            .stderr(std::process::Stdio::null())
            .status();
    }
    let _ = std::fs::remove_file(
        std::env::temp_dir().join("lovelacer_fixture_setsid_unset_token_child"),
    );
    assert!(
        !alive,
        "setsid descendant pid {pid} survived after clearing the spawn token"
    );
}

#[cfg(unix)]
#[test]
fn subprocess_double_fork_daemon_is_reaped() {
    reset_counter("daemon_escape_once");
    reset_counter("daemon_escape_child");
    let engine = Engine::builder()
        .worker_exe(fixture_exe())
        .restart_budget(1)
        .terminal(TerminalPolicy::ReturnError)
        .backoff(Duration::ZERO)
        .hang_timeout(Duration::from_secs(2))
        .kill_grace(Duration::from_millis(50))
        .build()
        .unwrap();
    let outcome = engine.run_unit("daemon_escape_once").unwrap();
    assert_eq!(outcome, RunOutcome::Success { restarts: 0 });
    let pid = read_fixture_pid("daemon_escape_child");
    let alive = pid_is_alive(&pid);
    if alive {
        let _ = std::process::Command::new("/bin/kill")
            .args(["-9", &pid])
            .stderr(std::process::Stdio::null())
            .status();
    }
    let _ =
        std::fs::remove_file(std::env::temp_dir().join("lovelacer_fixture_daemon_escape_child"));
    assert!(
        !alive,
        "double-fork daemon pid {pid} survived unit completion"
    );
}

#[cfg(unix)]
#[test]
fn subprocess_command_daemon_is_reaped() {
    reset_counter("command_daemon_once");
    reset_counter("command_daemon_child");
    let engine = Engine::builder()
        .worker_exe(fixture_exe())
        .restart_budget(1)
        .terminal(TerminalPolicy::ReturnError)
        .backoff(Duration::ZERO)
        .hang_timeout(Duration::from_secs(2))
        .kill_grace(Duration::from_millis(50))
        .build()
        .unwrap();
    let outcome = engine.run_unit("command_daemon_once").unwrap();
    assert_eq!(outcome, RunOutcome::Success { restarts: 0 });
    let pid = read_fixture_pid("command_daemon_child");
    let alive = pid_is_alive(&pid);
    if alive {
        let _ = std::process::Command::new("/bin/kill")
            .args(["-9", &pid])
            .stderr(std::process::Stdio::null())
            .status();
    }
    let _ =
        std::fs::remove_file(std::env::temp_dir().join("lovelacer_fixture_command_daemon_child"));
    assert!(
        !alive,
        "posix_spawn daemon pid {pid} survived unit completion"
    );
}

#[test]
fn subprocess_hang_kills_process_group() {
    reset_counter("hang_group_once");
    reset_counter("hang_group_child");
    let engine = Engine::builder()
        .worker_exe(fixture_exe())
        .restart_budget(2)
        .terminal(TerminalPolicy::ReturnError)
        .backoff(Duration::from_millis(5))
        .hang_timeout(Duration::from_millis(200))
        .kill_grace(Duration::from_millis(50))
        .build()
        .unwrap();
    let outcome = engine.run_unit("hang_group_once").unwrap();
    assert_eq!(outcome, RunOutcome::Success { restarts: 1 });
    let pid = read_fixture_pid("hang_group_child");
    let alive = pid_is_alive(&pid);
    let _ = std::fs::remove_file(std::env::temp_dir().join("lovelacer_fixture_hang_group_child"));
    assert!(!alive, "hang-kill left descendant pid {pid} running");
}

fn read_fixture_pid(tag: &str) -> String {
    std::fs::read_to_string(std::env::temp_dir().join(format!("lovelacer_fixture_{tag}")))
        .expect("descendant pid file")
        .trim()
        .to_string()
}

fn pid_is_alive(pid: &str) -> bool {
    #[cfg(unix)]
    {
        std::process::Command::new("/bin/kill")
            .args(["-0", pid])
            .stderr(std::process::Stdio::null())
            .status()
            .expect("probe descendant")
            .success()
    }
    #[cfg(windows)]
    {
        windows_pid_is_alive(pid)
    }
    #[cfg(all(not(unix), not(windows)))]
    {
        let _ = pid;
        false
    }
}

#[cfg(windows)]
fn windows_pid_is_alive(pid: &str) -> bool {
    let pid: u32 = pid.parse().expect("descendant pid");
    // SAFETY: OpenProcess / GetExitCodeProcess / CloseHandle query a fixture PID.
    unsafe extern "system" {
        fn OpenProcess(
            desired_access: u32,
            inherit_handle: i32,
            process_id: u32,
        ) -> *mut core::ffi::c_void;
        fn GetExitCodeProcess(process: *mut core::ffi::c_void, exit_code: *mut u32) -> i32;
        fn CloseHandle(handle: *mut core::ffi::c_void) -> i32;
    }
    const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
    const STILL_ACTIVE: u32 = 259;
    // SAFETY: query-only handle for the descendant PID written by the fixture.
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if handle.is_null() {
        return false;
    }
    let mut code = 0u32;
    // SAFETY: handle is a live OpenProcess result.
    let ok = unsafe { GetExitCodeProcess(handle, &mut code) };
    // SAFETY: close the query handle.
    unsafe {
        let _ = CloseHandle(handle);
    }
    ok != 0 && code == STILL_ACTIVE
}
