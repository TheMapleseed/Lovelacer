//! Default strategy: isolate units in a subprocess; kill and restart on fault.

use super::{FaultEvent, HealContext, HealStrategy, StrategyOutcome};
use crate::config::StrategyKind;
use crate::error::{Error, Result};
use crate::fault::{Fault, FaultKind};
use crate::unit::{self, take_reported};
use crate::{WORKER_ENV, WORKER_IPC_FD_ENV};
use std::io::Read;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

#[cfg(unix)]
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

/// Subprocess supervisor — Ada-style isolation by default.
#[derive(Debug, Clone)]
pub struct SubprocessSupervisor {
    /// When true, run the unit in-process (tests / constrained hosts).
    /// Default is `false` (real subprocess isolation).
    pub in_process: bool,
    /// Kill grace period reserved for future SIGTERM→SIGKILL escalation.
    pub kill_grace: Duration,
    /// Optional worker executable (defaults to current exe).
    pub worker_exe: Option<PathBuf>,
}

impl SubprocessSupervisor {
    /// Create a supervisor that spawns a real child process.
    pub fn new() -> Self {
        Self {
            in_process: false,
            kill_grace: Duration::from_millis(200),
            worker_exe: None,
        }
    }

    /// Create a supervisor that runs units in-process (no re-exec).
    pub fn in_process() -> Self {
        Self {
            in_process: true,
            kill_grace: Duration::from_millis(200),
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
            let _ = self.kill_grace;
            run_in_subprocess(ctx.unit.as_str(), self.worker_exe.as_ref())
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

fn run_in_subprocess(unit: &str, worker_exe: Option<&PathBuf>) -> Result<StrategyOutcome> {
    let exe = match worker_exe {
        Some(path) => path.clone(),
        None => std::env::current_exe().map_err(Error::Io)?,
    };

    #[cfg(unix)]
    {
        let (reader, writer) = unix_pipe()?;
        let writer_fd = writer.as_raw_fd();
        clear_cloexec(writer_fd)?;

        let mut child = Command::new(&exe)
            .env(WORKER_ENV, unit)
            .env(WORKER_IPC_FD_ENV, writer_fd.to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(Error::Io)?;

        // Parent closes writer so EOF is visible when the child exits.
        drop(writer);

        let mut reader_file = std::fs::File::from(reader);
        let fault_msg = read_length_prefixed(&mut reader_file).ok().flatten();
        let status = child.wait().map_err(Error::Io)?;
        map_exit_status(status, fault_msg)
    }

    #[cfg(not(unix))]
    {
        let mut child = Command::new(&exe)
            .env(WORKER_ENV, unit)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(Error::Io)?;
        let status = child.wait().map_err(Error::Io)?;
        map_exit_status(status, None)
    }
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

fn map_exit_status(
    status: std::process::ExitStatus,
    fault_msg: Option<String>,
) -> Result<StrategyOutcome> {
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
