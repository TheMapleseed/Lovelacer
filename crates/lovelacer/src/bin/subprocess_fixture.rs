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

fn hang_group_once() -> Result<(), String> {
    let n = bump("hang_group_once");
    if n == 0 {
        #[cfg(unix)]
        spawn_sigterm_ignoring_descendant()?;
        #[cfg(windows)]
        spawn_linger_descendant("hang_group_child")?;
        loop {
            std::thread::park();
        }
    }
    let _ = std::fs::remove_file(counter_path("hang_group_once"));
    Ok(())
}

#[cfg(unix)]
fn spawn_sigterm_ignoring_descendant() -> Result<(), String> {
    // SAFETY: fork in the worker fixture so hang-kill must signal the process
    // group; the child ignores SIGTERM and only exits on SIGKILL / group kill.
    let pid = unsafe { libc::fork() };
    if pid < 0 {
        return Err("fork descendant failed".into());
    }
    if pid == 0 {
        // SAFETY: ignore SIGTERM in the descendant so hang-kill must escalate.
        unsafe {
            libc::signal(libc::SIGTERM, libc::SIG_IGN);
        }
        loop {
            std::thread::park();
        }
    }
    std::fs::write(counter_path("hang_group_child"), pid.to_string())
        .map_err(|err| format!("write descendant pid: {err}"))?;
    Ok(())
}

fn fork_exit_once() -> Result<(), String> {
    let n = bump("fork_exit_once");
    if n == 0 {
        #[cfg(unix)]
        spawn_sigterm_ignoring_descendant_for("fork_exit_child")?;
        #[cfg(windows)]
        spawn_linger_descendant("fork_exit_child")?;
        // Parent exits while the descendant is still alive.
        return Ok(());
    }
    let _ = std::fs::remove_file(counter_path("fork_exit_once"));
    Ok(())
}

#[cfg(unix)]
fn setsid_exit_once() -> Result<(), String> {
    let n = bump("setsid_exit_once");
    if n == 0 {
        spawn_setsid_ipc_holder()?;
        // Parent exits; the session leader is outside the spawn process group
        // and still holds the IPC write end.
        return Ok(());
    }
    let _ = std::fs::remove_file(counter_path("setsid_exit_once"));
    Ok(())
}

#[cfg(unix)]
fn spawn_setsid_ipc_holder() -> Result<(), String> {
    spawn_setsid_holder("setsid_exit_child", false)
}

#[cfg(unix)]
fn setsid_unset_token_once() -> Result<(), String> {
    let n = bump("setsid_unset_token_once");
    if n == 0 {
        spawn_setsid_holder("setsid_unset_token_child", true)?;
        // Parent exits; the session leader cleared the spawn token so reap
        // must still kill it from the recorded pid/start-tick set.
        return Ok(());
    }
    let _ = std::fs::remove_file(counter_path("setsid_unset_token_once"));
    Ok(())
}

#[cfg(unix)]
#[cfg(unix)]
fn command_daemon_once() -> Result<(), String> {
    let n = bump("command_daemon_once");
    if n == 0 {
        let exe = std::env::current_exe().map_err(|err| format!("current_exe: {err}"))?;
        // posix_spawn/exec path: pthread_atfork does not run in this child.
        let _child = std::process::Command::new(exe)
            .arg("--lovelacer-daemon")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .map_err(|err| format!("spawn command daemon: {err}"))?;
        let path = counter_path("command_daemon_child");
        let mut spins = 0u32;
        while spins < 200 && !path.exists() {
            spins = spins.saturating_add(1);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        if !path.exists() {
            return Err("command daemon pid was not published".into());
        }
        return Ok(());
    }
    let _ = std::fs::remove_file(counter_path("command_daemon_once"));
    Ok(())
}

#[cfg(unix)]
fn close_inherited_fds() {
    let mut fd = 3i32;
    while fd < 1024 {
        // SAFETY: best-effort close of inherited descriptors after daemonizing.
        unsafe {
            libc::close(fd);
        }
        fd = fd.saturating_add(1);
    }
}

#[cfg(unix)]
fn run_command_daemon() {
    // SAFETY: leave the worker process group before daemonizing.
    unsafe {
        libc::setsid();
    }
    // SAFETY: double-fork so the daemon is reparented off the worker.
    let pid = unsafe { libc::fork() };
    if pid != 0 {
        // SAFETY: intermediate exits so the daemon is reparented.
        unsafe {
            libc::_exit(0);
        }
    }
    let _ = std::fs::write(
        counter_path("command_daemon_child"),
        std::process::id().to_string(),
    );
    // SAFETY: drop the spawn token so reap cannot rely on the environment.
    unsafe {
        libc::unsetenv(c"LOVELACER_WORKER_TOKEN".as_ptr());
    }
    close_inherited_fds();
    loop {
        std::thread::park();
    }
}

#[cfg(unix)]
fn daemon_escape_once() -> Result<(), String> {
    let n = bump("daemon_escape_once");
    if n == 0 {
        spawn_daemon_escape_holder()?;
        return Ok(());
    }
    let _ = std::fs::remove_file(counter_path("daemon_escape_once"));
    Ok(())
}

#[cfg(unix)]
fn spawn_daemon_escape_holder() -> Result<(), String> {
    use std::io::{Read, Write};

    let (mut reader, mut writer) = std::os::unix::net::UnixStream::pair()
        .map_err(|err| format!("daemon pid socket: {err}"))?;
    // SAFETY: first fork of a double-fork daemon escape.
    let pid = unsafe { libc::fork() };
    if pid < 0 {
        return Err("fork daemon intermediate failed".into());
    }
    if pid == 0 {
        drop(reader);
        // SAFETY: new session so process-group SIGKILL cannot reap this holder.
        unsafe {
            libc::setsid();
        }
        // SAFETY: second fork so the daemon is reparented off the worker.
        let inner = unsafe { libc::fork() };
        if inner < 0 {
            // SAFETY: abort the intermediate child after a failed fork.
            unsafe {
                libc::_exit(127);
            }
        }
        if inner > 0 {
            // SAFETY: intermediate child exits so the daemon is reparented.
            unsafe {
                libc::_exit(0);
            }
        }
        let daemon_pid = std::process::id();
        let _ = writer.write_all(&daemon_pid.to_le_bytes());
        drop(writer);
        // SAFETY: single-threaded post-fork daemon; unsetenv drops the
        // inherited spawn token so reap cannot rely on the environment.
        unsafe {
            libc::unsetenv(c"LOVELACER_WORKER_TOKEN".as_ptr());
        }
        loop {
            std::thread::park();
        }
    }
    drop(writer);
    let mut buf = [0u8; 4];
    reader
        .read_exact(&mut buf)
        .map_err(|_| "daemon pid publish failed".to_string())?;
    drop(reader);
    let daemon_pid = u32::from_le_bytes(buf);
    let mut status = 0;
    // SAFETY: reap the intermediate setsid child.
    let _ = unsafe { libc::waitpid(pid, &mut status, 0) };
    std::fs::write(counter_path("daemon_escape_child"), daemon_pid.to_string())
        .map_err(|err| format!("write daemon pid: {err}"))?;
    Ok(())
}

#[cfg(unix)]
fn spawn_setsid_holder(tag: &str, clear_token: bool) -> Result<(), String> {
    // SAFETY: fork so the child can leave the worker process group via setsid.
    let pid = unsafe { libc::fork() };
    if pid < 0 {
        return Err("fork setsid descendant failed".into());
    }
    if pid == 0 {
        // SAFETY: new session so process-group SIGKILL cannot reap this holder.
        unsafe {
            libc::setsid();
        }
        if clear_token {
            // SAFETY: single-threaded post-fork child; unsetenv drops the
            // inherited spawn token so reap cannot rely on the environment.
            unsafe {
                libc::unsetenv(c"LOVELACER_WORKER_TOKEN".as_ptr());
            }
        }
        loop {
            std::thread::park();
        }
    }
    std::fs::write(counter_path(tag), pid.to_string())
        .map_err(|err| format!("write setsid pid: {err}"))?;
    Ok(())
}

#[cfg(windows)]
fn spawn_linger_descendant(tag: &str) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|err| format!("current_exe: {err}"))?;
    let child = std::process::Command::new(exe)
        .arg("--lovelacer-linger")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|err| format!("spawn linger descendant: {err}"))?;
    let pid = child.id();
    // Dropping Child closes handles and leaves the process running; the
    // supervisor job must reap it with the worker.
    drop(child);
    std::fs::write(counter_path(tag), pid.to_string())
        .map_err(|err| format!("write descendant pid: {err}"))?;
    Ok(())
}

#[cfg(unix)]
fn spawn_sigterm_ignoring_descendant_for(tag: &str) -> Result<(), String> {
    // SAFETY: fork so the unit can leave a child that inherited worker FDs.
    let pid = unsafe { libc::fork() };
    if pid < 0 {
        return Err("fork descendant failed".into());
    }
    if pid == 0 {
        // SAFETY: ignore SIGTERM so only group SIGKILL ends the descendant.
        unsafe {
            libc::signal(libc::SIGTERM, libc::SIG_IGN);
        }
        loop {
            std::thread::park();
        }
    }
    std::fs::write(counter_path(tag), pid.to_string())
        .map_err(|err| format!("write descendant pid: {err}"))?;
    Ok(())
}

fn large_fault_once() -> Result<(), String> {
    let n = bump("large_fault_once");
    if n == 0 {
        // Larger than a typical pipe buffer so the supervisor must drain IPC
        // concurrently with wait.
        Err("L".repeat(96 * 1024))
    } else {
        let _ = std::fs::remove_file(counter_path("large_fault_once"));
        Ok(())
    }
}

static _KEEP: AtomicU32 = AtomicU32::new(0);

fn main() {
    let _ = _KEEP.fetch_add(1, Ordering::SeqCst);
    if std::env::args().any(|arg| arg == "--lovelacer-linger") {
        loop {
            std::thread::park();
        }
    }
    #[cfg(unix)]
    if std::env::args().any(|arg| arg == "--lovelacer-daemon") {
        run_command_daemon();
    }
    register_unit("always_ok", always_ok);
    register_unit("fail_twice", fail_twice);
    register_unit("abort_once", abort_once);
    register_unit("hang_once", hang_once);
    register_unit("hang_group_once", hang_group_once);
    register_unit("large_fault_once", large_fault_once);
    register_unit("fork_exit_once", fork_exit_once);
    #[cfg(unix)]
    register_unit("setsid_exit_once", setsid_exit_once);
    #[cfg(unix)]
    register_unit("setsid_unset_token_once", setsid_unset_token_once);
    #[cfg(unix)]
    register_unit("daemon_escape_once", daemon_escape_once);
    #[cfg(unix)]
    register_unit("command_daemon_once", command_daemon_once);
    Engine::enter_worker_if_needed();
    eprintln!("lovelacer_subprocess_fixture: supervisor mode (no worker env)");
}
