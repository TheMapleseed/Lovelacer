//! Default strategy: isolate units in a subprocess; kill and restart on fault.

use super::{FaultEvent, HealContext, HealStrategy, StrategyOutcome};
use crate::config::StrategyKind;
use crate::error::{Error, Result};
use crate::fault::{Fault, FaultKind};
use crate::unit::{self, take_reported};
use crate::{WORKER_AUTH_FD_ENV, WORKER_AUTH_MAGIC, WORKER_ENV, WORKER_IPC_FD_ENV};
use std::io::{Read, Write};
use std::path::PathBuf;
use std::process::{Child, Command, ExitStatus, Stdio};
use std::thread;
use std::time::{Duration, Instant};

#[cfg(unix)]
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

/// Bound on hang-poll loop iterations (Power of 10 Rule 2).
const MAX_HANG_POLL_ITERS: u32 = 1_000_000;
/// Sleep between `try_wait` polls while a hang timeout is active.
const HANG_POLL_SLICE: Duration = Duration::from_millis(10);

/// Subprocess supervisor — process isolation with optional hang kill.
#[derive(Debug, Clone)]
pub struct SubprocessSupervisor {
    /// When true, run the unit in-process (tests / constrained hosts).
    /// Default is `false` (real subprocess isolation).
    pub in_process: bool,
    /// After hang timeout, wait this long after soft-kill before hard-kill.
    pub kill_grace: Duration,
    /// Max wall time for a worker; [`Duration::ZERO`] waits until exit.
    pub hang_timeout: Duration,
    /// Optional worker executable (defaults to current exe).
    pub worker_exe: Option<PathBuf>,
}

impl SubprocessSupervisor {
    /// Create a supervisor that spawns a real child process.
    pub fn new() -> Self {
        Self {
            in_process: false,
            kill_grace: Duration::from_millis(200),
            hang_timeout: Duration::ZERO,
            worker_exe: None,
        }
    }

    /// Create a supervisor that runs units in-process (no re-exec).
    pub fn in_process() -> Self {
        Self {
            in_process: true,
            kill_grace: Duration::from_millis(200),
            hang_timeout: Duration::ZERO,
            worker_exe: None,
        }
    }
}

impl Default for SubprocessSupervisor {
    fn default() -> Self {
        Self::new()
    }
}

impl HealStrategy for SubprocessSupervisor {
    fn name(&self) -> &'static str {
        "subprocess_supervisor"
    }

    fn kind(&self) -> StrategyKind {
        StrategyKind::SubprocessSupervisor
    }

    fn run(&self, ctx: &mut HealContext) -> Result<StrategyOutcome> {
        if self.in_process {
            run_in_process(ctx.unit.as_str())
        } else {
            run_in_subprocess(RunSubprocessParams {
                unit: ctx.unit.as_str(),
                worker_exe: self.worker_exe.as_ref(),
                hang_timeout: self.hang_timeout,
                kill_grace: self.kill_grace,
            })
        }
    }

    fn heal(&self, event: FaultEvent<'_>) -> Result<()> {
        // Prior child is already reaped; apply backoff before the next spawn.
        event.ctx.record_fault(event.fault.clone());
        if !event.ctx.backoff.is_zero() {
            thread::sleep(event.ctx.backoff);
        }
        Ok(())
    }
}

/// Parameters for [`run_in_subprocess`].
struct RunSubprocessParams<'a> {
    unit: &'a str,
    worker_exe: Option<&'a PathBuf>,
    hang_timeout: Duration,
    kill_grace: Duration,
}

enum WaitOutcome {
    Exited(ExitStatus),
    Hung,
}

fn run_in_subprocess(params: RunSubprocessParams<'_>) -> Result<StrategyOutcome> {
    let exe = match params.worker_exe {
        Some(path) => path.clone(),
        None => std::env::current_exe().map_err(Error::Io)?,
    };

    #[cfg(unix)]
    {
        let (reader, writer) = unix_pipe()?;
        let writer_fd = writer.as_raw_fd();
        clear_cloexec(writer_fd)?;
        let auth_reader = write_worker_auth_pipe()?;
        let auth_fd = auth_reader.as_raw_fd();

        let mut command = Command::new(&exe);
        command
            .env(WORKER_ENV, params.unit)
            .env(WORKER_IPC_FD_ENV, writer_fd.to_string())
            .env(WORKER_AUTH_FD_ENV, auth_fd.to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit());
        // Put the worker in its own process group so hang-kill cannot
        // accidentally signal an unrelated recycled PID outside the group.
        // SAFETY: process_group(0) is a standard Unix spawn attribute.
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }

        let mut child = command.spawn().map_err(Error::Io)?;

        // Parent closes writer so EOF is visible when the child exits.
        drop(writer);
        drop(auth_reader);

        let wait = wait_child_with_hang_policy(
            &mut child,
            HangWaitParams {
                hang_timeout: params.hang_timeout,
                kill_grace: params.kill_grace,
            },
        )?;
        let mut reader_file = std::fs::File::from(reader);
        let fault_msg = read_length_prefixed(&mut reader_file).ok().flatten();
        match wait {
            WaitOutcome::Hung => Ok(StrategyOutcome::Faulted(Fault::hang(format!(
                "worker hung after {}ms; force-killed",
                params.hang_timeout.as_millis()
            )))),
            WaitOutcome::Exited(status) => map_exit_status(status, fault_msg),
        }
    }

    #[cfg(not(unix))]
    {
        let mut child = Command::new(&exe)
            .env(WORKER_ENV, params.unit)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(Error::Io)?;
        let wait = wait_child_with_hang_policy(
            &mut child,
            HangWaitParams {
                hang_timeout: params.hang_timeout,
                kill_grace: params.kill_grace,
            },
        )?;
        match wait {
            WaitOutcome::Hung => Ok(StrategyOutcome::Faulted(Fault::hang(format!(
                "worker hung after {}ms; force-killed",
                params.hang_timeout.as_millis()
            )))),
            WaitOutcome::Exited(status) => map_exit_status(status, None),
        }
    }
}

/// Parameters for [`wait_child_with_hang_policy`].
struct HangWaitParams {
    hang_timeout: Duration,
    kill_grace: Duration,
}

fn wait_child_with_hang_policy(child: &mut Child, params: HangWaitParams) -> Result<WaitOutcome> {
    if params.hang_timeout.is_zero() {
        let status = child.wait().map_err(Error::Io)?;
        return Ok(WaitOutcome::Exited(status));
    }

    let deadline = Instant::now() + params.hang_timeout;
    let mut iters = 0u32;
    while iters < MAX_HANG_POLL_ITERS {
        iters = iters.saturating_add(1);
        if let Some(status) = child.try_wait().map_err(Error::Io)? {
            return Ok(WaitOutcome::Exited(status));
        }
        if Instant::now() >= deadline {
            force_kill_child(child, params.kill_grace)?;
            return Ok(WaitOutcome::Hung);
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        let slice = if remaining < HANG_POLL_SLICE {
            remaining
        } else {
            HANG_POLL_SLICE
        };
        if !slice.is_zero() {
            thread::sleep(slice);
        }
    }
    force_kill_child(child, params.kill_grace)?;
    Ok(WaitOutcome::Hung)
}

fn force_kill_child(child: &mut Child, kill_grace: Duration) -> Result<()> {
    #[cfg(unix)]
    {
        terminate_unix(child, kill_grace)
    }
    #[cfg(not(unix))]
    {
        let _ = kill_grace;
        let _ = child.kill();
        let _ = child.wait();
        Ok(())
    }
}

#[cfg(unix)]
fn write_worker_auth_pipe() -> Result<OwnedFd> {
    let (reader, writer) = unix_pipe()?;
    clear_cloexec(reader.as_raw_fd())?;
    let mut token = [0u8; 32];
    getrandom::getrandom(&mut token)
        .map_err(|err| Error::Io(std::io::Error::other(format!("getrandom failed: {err}"))))?;
    {
        let mut out = std::fs::File::from(writer);
        out.write_all(WORKER_AUTH_MAGIC).map_err(Error::Io)?;
        out.write_all(&token).map_err(Error::Io)?;
        out.flush().map_err(Error::Io)?;
    }
    Ok(reader)
}

#[cfg(unix)]
fn terminate_unix(child: &mut Child, kill_grace: Duration) -> Result<()> {
    // Re-check liveness immediately before signaling to shrink the reuse window.
    if child.try_wait().map_err(Error::Io)?.is_some() {
        return Ok(());
    }

    #[cfg(target_os = "linux")]
    {
        if terminate_linux_pidfd(child, kill_grace)? {
            return Ok(());
        }
    }

    let pid = child.id() as libc::pid_t;
    // Prefer process-group signal (we spawned with process_group(0)).
    // SAFETY: negative pgid signals the worker's group created at spawn.
    let _ = unsafe { libc::kill(-pid, libc::SIGTERM) };
    // SAFETY: also target the exact child pid we still track.
    let _ = unsafe { libc::kill(pid, libc::SIGTERM) };

    let grace_deadline = Instant::now() + kill_grace;
    let mut grace_iters = 0u32;
    while grace_iters < MAX_HANG_POLL_ITERS {
        grace_iters = grace_iters.saturating_add(1);
        if let Some(_status) = child.try_wait().map_err(Error::Io)? {
            return Ok(());
        }
        if Instant::now() >= grace_deadline {
            break;
        }
        thread::sleep(HANG_POLL_SLICE);
    }

    if child.try_wait().map_err(Error::Io)?.is_some() {
        return Ok(());
    }
    // SAFETY: escalate to the worker process group created at spawn.
    let _ = unsafe { libc::kill(-pid, libc::SIGKILL) };
    // SAFETY: escalate to the tracked child pid after grace.
    let _ = unsafe { libc::kill(pid, libc::SIGKILL) };
    let _ = child.wait();
    Ok(())
}

/// Linux pidfd-based terminate. Returns `true` when pidfd path was used.
#[cfg(target_os = "linux")]
fn terminate_linux_pidfd(child: &mut Child, kill_grace: Duration) -> Result<bool> {
    let pid = child.id() as libc::pid_t;
    // SAFETY: pidfd_open on a live child pid we still own.
    let pidfd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0_i32) };
    if pidfd < 0 {
        return Ok(false);
    }
    let pidfd = pidfd as i32;
    // SAFETY: pidfd_send_signal to the pidfd referencing this child.
    let _ = unsafe {
        libc::syscall(
            libc::SYS_pidfd_send_signal,
            pidfd,
            libc::SIGTERM,
            std::ptr::null_mut::<libc::c_void>(),
            0_i32,
        )
    };
    let grace_deadline = Instant::now() + kill_grace;
    let mut grace_iters = 0u32;
    while grace_iters < MAX_HANG_POLL_ITERS {
        grace_iters = grace_iters.saturating_add(1);
        if child.try_wait().map_err(Error::Io)?.is_some() {
            // SAFETY: close pidfd we opened.
            let _ = unsafe { libc::close(pidfd) };
            return Ok(true);
        }
        if Instant::now() >= grace_deadline {
            break;
        }
        thread::sleep(HANG_POLL_SLICE);
    }
    // SAFETY: escalate via the same pidfd (no PID reuse).
    let _ = unsafe {
        libc::syscall(
            libc::SYS_pidfd_send_signal,
            pidfd,
            libc::SIGKILL,
            std::ptr::null_mut::<libc::c_void>(),
            0_i32,
        )
    };
    let _ = child.wait();
    // SAFETY: close pidfd we opened.
    let _ = unsafe { libc::close(pidfd) };
    Ok(true)
}

#[cfg(unix)]
fn unix_pipe() -> Result<(OwnedFd, OwnedFd)> {
    let mut fds = [0i32; 2];
    // SAFETY: `pipe` writes two FDs into a valid two-int buffer.
    let rc = unsafe { libc::pipe(fds.as_mut_ptr()) };
    if rc != 0 {
        return Err(Error::Io(std::io::Error::last_os_error()));
    }
    // SAFETY: `fds[0]` was just opened by `pipe` as the read end.
    let reader = unsafe { OwnedFd::from_raw_fd(fds[0]) };
    // SAFETY: `fds[1]` was just opened by `pipe` as the write end.
    let writer = unsafe { OwnedFd::from_raw_fd(fds[1]) };
    Ok((reader, writer))
}

#[cfg(unix)]
fn clear_cloexec(fd: i32) -> Result<()> {
    // SAFETY: `fcntl` on a pipe FD owned by this process.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
    if flags < 0 {
        return Err(Error::Io(std::io::Error::last_os_error()));
    }
    let new_flags = flags & !libc::FD_CLOEXEC;
    // SAFETY: `fcntl` F_SETFD with flags derived above.
    let rc = unsafe { libc::fcntl(fd, libc::F_SETFD, new_flags) };
    if rc != 0 {
        return Err(Error::Io(std::io::Error::last_os_error()));
    }
    Ok(())
}

fn map_exit_status(status: ExitStatus, fault_msg: Option<String>) -> Result<StrategyOutcome> {
    if status.success() {
        return Ok(StrategyOutcome::Success);
    }

    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        if let Some(sig) = status.signal() {
            return Ok(StrategyOutcome::Faulted(Fault::new(
                FaultKind::SignalExit(sig),
                fault_msg.unwrap_or_else(|| format!("worker killed by signal {sig}")),
            )));
        }
    }

    let code = status.code().unwrap_or(-1);
    let kind = if code == 1 {
        FaultKind::Reported
    } else {
        FaultKind::NonZeroExit(code)
    };
    Ok(StrategyOutcome::Faulted(Fault::new(
        kind,
        fault_msg.unwrap_or_else(|| format!("worker exited with status {code}")),
    )))
}

fn read_length_prefixed(reader: &mut impl Read) -> Result<Option<String>> {
    let mut len_buf = [0u8; 4];
    match reader.read_exact(&mut len_buf) {
        Ok(()) => {}
        Err(err) if err.kind() == std::io::ErrorKind::UnexpectedEof => return Ok(None),
        Err(err) => return Err(Error::Io(err)),
    }
    let len = u32::from_le_bytes(len_buf) as usize;
    const MAX: usize = 64 * 1024;
    if len > MAX {
        return Err(Error::InvalidArgument(format!(
            "IPC fault message too large: {len} bytes"
        )));
    }
    let mut buf = vec![0u8; len];
    reader.read_exact(&mut buf).map_err(Error::Io)?;
    Ok(Some(String::from_utf8_lossy(&buf).into_owned()))
}

/// Run a registered unit inside the current process.
pub fn run_in_process(unit: &str) -> Result<StrategyOutcome> {
    match unit::run_registered(unit) {
        Ok(()) => Ok(StrategyOutcome::Success),
        Err(err) => {
            if let Some(msg) = take_reported(&err) {
                Ok(StrategyOutcome::Faulted(Fault::reported(msg.to_string())))
            } else if matches!(err, Error::UnknownUnit(_)) {
                Err(err)
            } else {
                Ok(StrategyOutcome::Faulted(Fault::new(
                    FaultKind::UnexpectedDeath,
                    err.to_string(),
                )))
            }
        }
    }
}
