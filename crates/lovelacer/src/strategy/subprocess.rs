//! Default strategy: isolate units in a subprocess; kill and restart on fault.

use super::{FaultEvent, HealContext, HealStrategy, StrategyOutcome};
#[cfg(windows)]
use crate::WORKER_AUTH_HANDLE_ENV;
#[cfg(any(windows, all(not(unix), not(windows))))]
use crate::WORKER_ENV;
use crate::config::StrategyKind;
use crate::error::{Error, Result};
use crate::fault::{Fault, FaultKind};
use crate::unit::{self, take_reported};
#[cfg(unix)]
use crate::{
    MAX_IPC_FAULT_BYTES, WORKER_AUTH_FD_ENV, WORKER_ENV, WORKER_IPC_FD_ENV, WORKER_NOTIFY_FD_ENV,
};
use crate::{WORKER_AUTH_MAGIC, WORKER_AUTH_RECORD_LEN, WORKER_AUTH_TOKEN_LEN};
#[cfg(any(target_os = "linux", target_os = "android"))]
use std::ffi::{CStr, CString};
#[cfg(unix)]
use std::io::Read;
#[cfg(unix)]
use std::io::Write;
use std::path::PathBuf;
use std::process::ExitStatus;
#[cfg(unix)]
use std::process::{Child, Command, Stdio};
#[cfg(unix)]
use std::sync::Arc;
use std::sync::Mutex;
#[cfg(unix)]
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

/// Serializes pipe create / CLOEXEC clear / spawn so a concurrent fork cannot
/// inherit auth/IPC FDs during the macOS (non-atomic CLOEXEC) window.
#[cfg(unix)]
static WORKER_SPAWN_LOCK: Mutex<()> = Mutex::new(());

/// Serializes auth-HANDLE inherit bit + CreateProcess so a concurrent spawn
/// cannot inherit the auth read HANDLE mid-window.
#[cfg(windows)]
static WORKER_SPAWN_LOCK: Mutex<()> = Mutex::new(());

/// Concurrent Unix units share one process-wide child-subreaper setting.
#[cfg(unix)]
static SUBREAPER_HOLDERS: AtomicUsize = AtomicUsize::new(0);
#[cfg(unix)]
static SUBREAPER_OWNED: AtomicBool = AtomicBool::new(false);

#[cfg(unix)]
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

/// Sleep between `try_wait` polls while a hang timeout is active.
const HANG_POLL_SLICE: Duration = Duration::from_millis(10);

/// Poll-loop upper bound derived from `timeout` (Power of 10 Rule 2).
///
/// Must cover the full configured hang/grace window; a fixed cap shorter than
/// `hang_timeout` would force-kill a still-running worker.
fn poll_iter_bound(timeout: Duration) -> u32 {
    let slice_ms = HANG_POLL_SLICE.as_millis().max(1);
    let slices = timeout.as_millis() / slice_ms;
    let bound = slices.saturating_add(32);
    u32::try_from(bound).unwrap_or(u32::MAX)
}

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
        None => crate::paths::current_exe_path()?,
    };

    #[cfg(unix)]
    {
        // Hold across pipe create → spawn. Auth/IPC FDs stay CLOEXEC in the
        // parent so a concurrent spawn/exec cannot inherit them; pre_exec
        // clears CLOEXEC only in the worker child before exec.
        let _spawn_guard = WORKER_SPAWN_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let (reader, writer) = unix_pipe()?;
        let writer_fd = writer.as_raw_fd();
        let auth_reader = write_worker_auth_pipe()?;
        let auth_fd = auth_reader.as_raw_fd();
        let (notify_reader, notify_writer) = unix_pipe()?;
        let notify_fd = notify_writer.as_raw_fd();

        let spawn_token = fresh_spawn_token()?;
        #[cfg(any(target_os = "linux", target_os = "android"))]
        let linux_cgroup = linux_prepare_worker_cgroup(&spawn_token);
        #[cfg(any(target_os = "linux", target_os = "android"))]
        let linux_cgroup_procs = match linux_cgroup.as_ref() {
            Some(dir) => {
                use std::os::unix::ffi::OsStrExt;
                Some(
                    CString::new(dir.join("cgroup.procs").as_os_str().as_bytes()).map_err(
                        |_| {
                            Error::Internal(
                                "linux cgroup.procs path contains an interior NUL".into(),
                            )
                        },
                    )?,
                )
            }
            None => None,
        };
        let mut command = Command::new(&exe);
        command
            .env(WORKER_ENV, params.unit)
            .env(WORKER_IPC_FD_ENV, writer_fd.to_string())
            .env(WORKER_AUTH_FD_ENV, auth_fd.to_string())
            .env(WORKER_SPAWN_TOKEN_ENV, &spawn_token)
            .env(WORKER_NOTIFY_FD_ENV, notify_fd.to_string())
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::inherit());
        // Put the worker in its own process group so hang-kill cannot
        // accidentally signal an unrelated recycled PID outside the group.
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
            let keep = KeepWorkerFds {
                auth: auth_fd,
                ipc: writer_fd,
                notify: notify_fd,
            };
            #[cfg(any(target_os = "linux", target_os = "android"))]
            let cgroup_procs_child = linux_cgroup_procs.clone();
            // SAFETY: pre_exec runs only in the child after fork: clear CLOEXEC
            // on auth/IPC so they survive exec, then close surplus FDs and stop
            // until the supervisor has armed descendant tracking.
            unsafe {
                command.pre_exec(move || {
                    prepare_worker_fds(keep)?;
                    #[cfg(any(target_os = "linux", target_os = "android"))]
                    if let Some(path) = cgroup_procs_child.as_ref() {
                        linux_attach_self_to_cgroup(path.as_c_str())?;
                    }
                    Ok(())
                });
            }
        }

        let _subreaper = enable_child_subreaper();
        let mut child = match command.spawn() {
            Ok(child) => child,
            Err(err) => {
                #[cfg(any(target_os = "linux", target_os = "android"))]
                if let Some(dir) = linux_cgroup.as_ref() {
                    let _ = std::fs::remove_dir(dir);
                }
                return Err(Error::Io(err));
            }
        };
        // Open pidfd immediately after spawn while the PID still refers to
        // this child, so hang-kill cannot race a recycled PID.
        #[cfg(any(target_os = "linux", target_os = "android"))]
        let pidfd = open_linux_pidfd(child.id());
        #[cfg(not(any(target_os = "linux", target_os = "android")))]
        let pidfd: Option<OwnedFd> = None;
        let start_tick = unix_pid_start_tick_retry(child.id() as libc::pid_t);
        let (notify_dev, notify_ino) = match unix_fd_dev_ino(&notify_reader) {
            Ok(ids) => ids,
            Err(err) => {
                let _ = child.kill();
                let _ = child.wait();
                #[cfg(any(target_os = "linux", target_os = "android"))]
                if let Some(dir) = linux_cgroup.as_ref() {
                    let _ = linux_kill_worker_cgroup(Some(dir.as_path()));
                }
                return Err(err);
            }
        };
        let tracker = Arc::new(DescendantTracker::new(DescendantTrackerNew {
            worker: child.id() as libc::pid_t,
            worker_tick: start_tick,
            token: spawn_token,
            notify_dev,
            notify_ino,
        }));
        let scan_stop = Arc::new(AtomicBool::new(false));
        let scan_stop_thread = Arc::clone(&scan_stop);
        let scan_tracker = Arc::clone(&tracker);
        let scanner = thread::spawn(move || {
            while !scan_stop_thread.load(Ordering::SeqCst) {
                scan_tracker.refresh();
                thread::yield_now();
            }
        });
        let notify_stop = Arc::clone(&scan_stop);
        let notify_tracker = Arc::clone(&tracker);
        let notify_reader_file = std::fs::File::from(notify_reader);
        let notifier = thread::spawn(move || {
            read_descendant_notifications(NotifyReadParams {
                reader: notify_reader_file,
                tracker: &notify_tracker,
                stop: &notify_stop,
            });
        });
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        let fork_armed = Arc::new(AtomicBool::new(false));
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        let fork_watch = {
            let fork_stop = Arc::clone(&scan_stop);
            let fork_tracker = Arc::clone(&tracker);
            let fork_armed_thread = Arc::clone(&fork_armed);
            let worker = child.id() as libc::pid_t;
            thread::spawn(move || {
                watch_apple_forks(AppleForkWatch {
                    worker,
                    stop: &fork_stop,
                    tracker: &fork_tracker,
                    armed: &fork_armed_thread,
                });
            })
        };
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        {
            let mut spins = 0u32;
            while !fork_armed.load(Ordering::SeqCst) && spins < 500 {
                spins = spins.saturating_add(1);
                thread::sleep(Duration::from_millis(1));
            }
            if !fork_armed.load(Ordering::SeqCst) {
                tracker.scan_failed.store(true, Ordering::SeqCst);
            }
        }

        match wait_until_worker_stopped(child.id() as libc::pid_t) {
            Ok(WorkerArmState::Stopped) => {
                tracker.refresh();
                // SAFETY: worker stopped itself until tracking was armed.
                let _ = unsafe { libc::kill(child.id() as libc::pid_t, libc::SIGCONT) };
            }
            Ok(WorkerArmState::Exited) => {
                // Early exit is a unit fault; continue into wait/reap so the
                // engine can restart instead of treating this as Internal.
            }
            Err(_) => {
                let pid = child.id() as libc::pid_t;
                signal_worker_process_group(pid, libc::SIGKILL);
                signal_unreaped_worker(pid, libc::SIGKILL);
            }
        }

        // Parent closes writer so EOF is visible when the child exits.
        drop(writer);
        drop(auth_reader);
        drop(notify_writer);
        drop(_spawn_guard);

        // Drain IPC concurrently with wait so a fault message larger than the
        // pipe buffer cannot deadlock the worker in write_ipc_fault.
        let reader_file = std::fs::File::from(reader);
        let wait_done = Arc::new(AtomicBool::new(false));
        let wait_done_reader = Arc::clone(&wait_done);
        let drain_budget = ipc_drain_budget(params.hang_timeout);
        let ipc = thread::spawn(move || {
            read_length_prefixed_until(IpcDrainParams {
                reader: reader_file,
                wait_done: &wait_done_reader,
                drain_budget,
            })
        });

        let hang_params = HangWaitParams {
            hang_timeout: params.hang_timeout,
            kill_grace: params.kill_grace,
            pidfd: pidfd.as_ref(),
            start_tick,
            tracker: tracker.as_ref(),
        };
        let wait = wait_child_with_hang_policy(&mut child, hang_params);
        if wait.is_err() {
            let _ = force_kill_child(
                &mut child,
                &HangWaitParams {
                    hang_timeout: params.hang_timeout,
                    kill_grace: params.kill_grace,
                    pidfd: pidfd.as_ref(),
                    start_tick,
                    tracker: tracker.as_ref(),
                },
            );
        }
        tracker.mark_dead();
        scan_stop.store(true, Ordering::SeqCst);
        let _ = scanner.join();
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        let _ = fork_watch.join();
        let _ = notifier.join();
        tracker.reap_descendants();
        #[cfg(any(target_os = "linux", target_os = "android"))]
        if let Some(dir) = linux_cgroup.as_ref()
            && linux_kill_worker_cgroup(Some(dir.as_path())).is_err()
        {
            tracker.contain_failed.store(true, Ordering::SeqCst);
            tracker.scan_failed.store(true, Ordering::SeqCst);
        }
        wait_done.store(true, Ordering::SeqCst);
        let fault_msg = match ipc.join() {
            Ok(Ok(msg)) => msg,
            Ok(Err(err)) => {
                tracker.containment_result()?;
                return Err(err);
            }
            Err(_) => None,
        };
        tracker.containment_result()?;
        let wait = wait?;
        match wait {
            WaitOutcome::Hung => Ok(StrategyOutcome::Faulted(Fault::hang(format!(
                "worker hung after {}ms; force-killed",
                params.hang_timeout.as_millis()
            )))),
            WaitOutcome::Exited(status) => map_exit_status(status, fault_msg),
        }
    }

    #[cfg(windows)]
    {
        // Named-pipe auth (no inheritable HANDLE) + CreateProcess HANDLE_LIST
        // so only stderr is inherited — concurrent host CreateProcess cannot
        // steal the auth channel, and workers do not inherit unrelated HANDLEs.
        // Hold the spawn lock only across create+spawn; connect uses a timed
        // overlapped wait so a stuck worker cannot pin the lock forever.
        let auth = {
            let _spawn_guard = WORKER_SPAWN_LOCK
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let auth = create_worker_auth_named_pipe()?;
            let child = spawn_windows_worker_restricted(SpawnWindowsParams {
                exe: &exe,
                unit: params.unit,
                auth_pipe: &auth.pipe_name,
            })?;
            drop(_spawn_guard);
            (auth, child)
        };
        let (auth, mut child) = auth;
        if let Err(err) = finish_worker_auth_named_pipe(FinishAuthPipeParams {
            auth,
            worker_pid: child.pid,
        }) {
            let _ = force_kill_windows_child(&mut child, params.kill_grace);
            return Ok(StrategyOutcome::Faulted(Fault::hang(format!(
                "worker auth connect failed: {err}"
            ))));
        }
        let wait = wait_windows_child_with_hang_policy(WindowsHangWaitParams {
            child: &mut child,
            hang_timeout: params.hang_timeout,
            kill_grace: params.kill_grace,
        });
        // Job close / terminate must run even when wait fails so descendants
        // cannot outlive the worker.
        terminate_windows_job(&child)?;
        let wait = wait?;
        match wait {
            WaitOutcome::Hung => Ok(StrategyOutcome::Faulted(Fault::hang(format!(
                "worker hung after {}ms; force-killed",
                params.hang_timeout.as_millis()
            )))),
            WaitOutcome::Exited(status) => map_exit_status(status, None),
        }
    }

    #[cfg(all(not(unix), not(windows)))]
    {
        let _ = params;
        let _ = exe;
        Err(Error::StrategyUnavailable(
            "subprocess workers require Unix AUTH_FD or Windows AUTH_HANDLE".into(),
        ))
    }
}

/// Parameters for [`wait_child_with_hang_policy`].
#[cfg(unix)]
struct HangWaitParams<'a> {
    hang_timeout: Duration,
    kill_grace: Duration,
    /// Linux/Android pidfd opened at spawn (held across wait/kill).
    pidfd: Option<&'a OwnedFd>,
    /// Kernel start tick captured at spawn (PID-reuse defense on non-pidfd hosts).
    start_tick: Option<u64>,
    /// Descendants that left the spawn process group (`setsid` / `setpgid`).
    tracker: &'a DescendantTracker,
}

#[cfg(unix)]
fn wait_child_with_hang_policy(
    child: &mut Child,
    params: HangWaitParams<'_>,
) -> Result<WaitOutcome> {
    params.tracker.refresh();
    if params.hang_timeout.is_zero() {
        let status = wait_unix_worker_exit(child, params.tracker)?;
        return Ok(WaitOutcome::Exited(status));
    }

    let deadline = Instant::now() + params.hang_timeout;
    let max_iters = poll_iter_bound(params.hang_timeout);
    let mut iters = 0u32;
    while iters < max_iters {
        iters = iters.saturating_add(1);
        params.tracker.refresh();
        if let Some(status) = poll_unix_worker_exit(child, params.tracker)? {
            return Ok(WaitOutcome::Exited(status));
        }
        if Instant::now() >= deadline {
            force_kill_child(child, &params)?;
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
    // Poll-cap exhausted: still honor the configured hang window before kill.
    if Instant::now() < deadline {
        params.tracker.refresh();
        if let Some(status) = poll_unix_worker_exit(child, params.tracker)? {
            return Ok(WaitOutcome::Exited(status));
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if !remaining.is_zero() {
            thread::sleep(remaining);
        }
        params.tracker.refresh();
        if let Some(status) = poll_unix_worker_exit(child, params.tracker)? {
            return Ok(WaitOutcome::Exited(status));
        }
    }
    force_kill_child(child, &params)?;
    Ok(WaitOutcome::Hung)
}

/// Block until the worker leader exits, then SIGKILL leftover group members
/// before reaping so a fork-without-exec child cannot keep the IPC pipe open.
#[cfg(unix)]
fn wait_unix_worker_exit(child: &mut Child, tracker: &DescendantTracker) -> Result<ExitStatus> {
    let pid = child.id() as libc::pid_t;
    let mut spins = 0u32;
    while spins < u32::MAX {
        spins = spins.saturating_add(1);
        tracker.refresh();
        match unix_waitid_child_state(pid)? {
            UnixChildState::Exited => {
                return reap_unix_worker_after_group_kill(UnixReapParams {
                    child,
                    pid,
                    tracker,
                });
            }
            UnixChildState::NotOurs => return child.wait().map_err(Error::Io),
            UnixChildState::Running => thread::sleep(HANG_POLL_SLICE),
        }
    }
    Err(Error::Internal("worker wait exceeded poll bound".into()))
}

/// Non-reaping exit poll. On exit, kill the spawn-time process group first so
/// the leader PID stays pinned and IPC writers inherited across `fork` close.
#[cfg(unix)]
fn poll_unix_worker_exit(
    child: &mut Child,
    tracker: &DescendantTracker,
) -> Result<Option<ExitStatus>> {
    let pid = child.id() as libc::pid_t;
    match unix_waitid_child_state(pid)? {
        UnixChildState::Exited => Ok(Some(reap_unix_worker_after_group_kill(UnixReapParams {
            child,
            pid,
            tracker,
        })?)),
        UnixChildState::NotOurs => child.try_wait().map_err(Error::Io),
        UnixChildState::Running => Ok(None),
    }
}

#[cfg(unix)]
struct UnixReapParams<'a> {
    child: &'a mut Child,
    pid: libc::pid_t,
    tracker: &'a DescendantTracker,
}

#[cfg(unix)]
fn reap_unix_worker_after_group_kill(params: UnixReapParams<'_>) -> Result<ExitStatus> {
    let UnixReapParams {
        child,
        pid,
        tracker,
    } = params;
    // Zombie leader pins PID/pgid until wait; descendants must not outlive the unit.
    tracker.refresh();
    tracker.mark_dead();
    tracker.reap_descendants();
    signal_worker_process_group(pid, libc::SIGKILL);
    let status = child.wait().map_err(Error::Io)?;
    tracker.reap_descendants();
    Ok(status)
}

#[cfg(unix)]
fn force_kill_child(child: &mut Child, params: &HangWaitParams<'_>) -> Result<()> {
    terminate_unix(
        child,
        KillChildParams {
            kill_grace: params.kill_grace,
            pidfd: params.pidfd,
            start_tick: params.start_tick,
            tracker: params.tracker,
        },
    )
}

/// Parameters for Unix terminate.
#[cfg(unix)]
struct KillChildParams<'a> {
    kill_grace: Duration,
    /// Held from spawn on Linux/Android; unused on other Unix targets.
    #[cfg_attr(not(any(target_os = "linux", target_os = "android")), allow(dead_code))]
    pidfd: Option<&'a OwnedFd>,
    /// Spawn-time kernel start tick for PID-reuse checks.
    start_tick: Option<u64>,
    tracker: &'a DescendantTracker,
}

fn fresh_nonzero_auth_token() -> Result<[u8; WORKER_AUTH_TOKEN_LEN]> {
    let mut token = [0u8; WORKER_AUTH_TOKEN_LEN];
    let mut attempts = 0u32;
    while attempts < 8 {
        attempts = attempts.saturating_add(1);
        getrandom::getrandom(&mut token)
            .map_err(|err| Error::Io(std::io::Error::other(format!("getrandom failed: {err}"))))?;
        if !token.iter().all(|b| *b == 0) {
            return Ok(token);
        }
    }
    Err(Error::Internal(
        "getrandom returned an all-zero worker auth token".into(),
    ))
}

fn encode_auth_record(supervisor_pid: u32, token: &[u8; WORKER_AUTH_TOKEN_LEN]) -> Vec<u8> {
    let mut record = Vec::with_capacity(WORKER_AUTH_RECORD_LEN);
    record.extend_from_slice(WORKER_AUTH_MAGIC);
    record.extend_from_slice(&supervisor_pid.to_le_bytes());
    record.extend_from_slice(token);
    record
}

fn current_supervisor_pid_u32() -> u32 {
    std::process::id()
}

/// Bound on waiting for the worker to open the auth named pipe.
#[cfg(windows)]
const AUTH_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);

#[cfg(windows)]
struct WindowsAuthNamedPipe {
    pipe_name: String,
    server: std::os::windows::io::OwnedHandle,
}

#[cfg(windows)]
struct SpawnWindowsParams<'a> {
    exe: &'a std::path::Path,
    unit: &'a str,
    auth_pipe: &'a str,
}

#[cfg(windows)]
struct FinishAuthPipeParams {
    auth: WindowsAuthNamedPipe,
    worker_pid: u32,
}

#[cfg(windows)]
struct WindowsChild {
    process: std::os::windows::io::OwnedHandle,
    job: std::os::windows::io::OwnedHandle,
    pid: u32,
}

/// Creator-user-only security descriptor for the auth named pipe.
#[cfg(windows)]
struct WindowsPipeSecurity {
    attrs: WindowsSecurityAttributes,
    descriptor: *mut core::ffi::c_void,
}

#[cfg(windows)]
#[repr(C)]
struct WindowsSecurityAttributes {
    n_length: u32,
    lp_security_descriptor: *mut core::ffi::c_void,
    b_inherit_handle: i32,
}

#[cfg(windows)]
impl Drop for WindowsPipeSecurity {
    fn drop(&mut self) {
        if !self.descriptor.is_null() {
            // SAFETY: descriptor was allocated by ConvertStringSecurityDescriptorToSecurityDescriptorW.
            unsafe extern "system" {
                fn LocalFree(mem: *mut core::ffi::c_void) -> *mut core::ffi::c_void;
            }
            // SAFETY: descriptor was allocated by the security-descriptor converter.
            unsafe {
                let _ = LocalFree(self.descriptor);
            }
            self.descriptor = std::ptr::null_mut();
        }
    }
}

#[cfg(windows)]
fn windows_creator_only_pipe_security() -> Result<WindowsPipeSecurity> {
    use std::mem::size_of;
    use std::os::windows::io::RawHandle;

    // SAFETY: advapi32 token + SDDL helpers.
    unsafe extern "system" {
        fn GetCurrentProcess() -> RawHandle;
        fn OpenProcessToken(
            process_handle: RawHandle,
            desired_access: u32,
            token_handle: *mut RawHandle,
        ) -> i32;
        fn GetTokenInformation(
            token_handle: RawHandle,
            token_information_class: u32,
            token_information: *mut core::ffi::c_void,
            token_information_length: u32,
            return_length: *mut u32,
        ) -> i32;
        fn ConvertSidToStringSidW(sid: *mut core::ffi::c_void, string_sid: *mut *mut u16) -> i32;
        fn ConvertStringSecurityDescriptorToSecurityDescriptorW(
            string_security_descriptor: *const u16,
            revision: u32,
            security_descriptor: *mut *mut core::ffi::c_void,
            security_descriptor_size: *mut u32,
        ) -> i32;
        fn LocalFree(mem: *mut core::ffi::c_void) -> *mut core::ffi::c_void;
        fn CloseHandle(h_object: RawHandle) -> i32;
    }

    const TOKEN_QUERY: u32 = 0x0008;
    const TOKEN_USER: u32 = 1;
    const SDDL_REVISION_1: u32 = 1;

    let mut token: RawHandle = std::ptr::null_mut();
    // SAFETY: open the current process token for TokenUser query.
    let opened = unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) };
    if opened == 0 {
        return Err(Error::Io(std::io::Error::last_os_error()));
    }
    let mut needed = 0u32;
    // SAFETY: size probe for TokenUser.
    let _ = unsafe { GetTokenInformation(token, TOKEN_USER, std::ptr::null_mut(), 0, &mut needed) };
    if needed == 0 {
        // SAFETY: close the process token after a failed size probe.
        unsafe {
            let _ = CloseHandle(token);
        }
        return Err(Error::Io(std::io::Error::last_os_error()));
    }
    let mut buf = vec![0u8; needed as usize];
    // SAFETY: fetch TokenUser into the sized buffer.
    let got = unsafe {
        GetTokenInformation(
            token,
            TOKEN_USER,
            buf.as_mut_ptr().cast(),
            needed,
            &mut needed,
        )
    };
    // SAFETY: close the process token.
    unsafe {
        let _ = CloseHandle(token);
    }
    if got == 0 {
        return Err(Error::Io(std::io::Error::last_os_error()));
    }
    // TOKEN_USER is { SID *User; DWORD Attributes } — SID pointer is first field.
    // SAFETY: TokenUser layout stores the SID pointer as the first field.
    let sid_ptr = unsafe { *(buf.as_ptr() as *const *mut core::ffi::c_void) };
    if sid_ptr.is_null() {
        return Err(Error::Internal("TokenUser SID missing".into()));
    }
    let mut sid_str: *mut u16 = std::ptr::null_mut();
    // SAFETY: convert the user SID to an SDDL SID string.
    let sid_ok = unsafe { ConvertSidToStringSidW(sid_ptr, &mut sid_str) };
    if sid_ok == 0 || sid_str.is_null() {
        return Err(Error::Io(std::io::Error::last_os_error()));
    }
    // Build `D:P(A;;GA;;;<user-sid>)` — only the creating user may open the pipe.
    let mut sddl = String::from("D:P(A;;GA;;;");
    let mut index = 0usize;
    loop {
        // SAFETY: sid_str is a LocalAlloc NUL-terminated UTF-16 string.
        let unit = unsafe { *sid_str.add(index) };
        if unit == 0 {
            break;
        }
        if let Some(ch) = char::from_u32(u32::from(unit)) {
            sddl.push(ch);
        }
        index = index.saturating_add(1);
        if index > 256 {
            break;
        }
    }
    sddl.push(')');
    // SAFETY: free the SID string.
    unsafe {
        let _ = LocalFree(sid_str.cast());
    }

    let sddl_wide: Vec<u16> = sddl.encode_utf16().chain(core::iter::once(0)).collect();
    let mut sd: *mut core::ffi::c_void = std::ptr::null_mut();
    // SAFETY: parse SDDL into a self-relative security descriptor.
    let sd_ok = unsafe {
        ConvertStringSecurityDescriptorToSecurityDescriptorW(
            sddl_wide.as_ptr(),
            SDDL_REVISION_1,
            &mut sd,
            std::ptr::null_mut(),
        )
    };
    if sd_ok == 0 || sd.is_null() {
        return Err(Error::Io(std::io::Error::last_os_error()));
    }
    Ok(WindowsPipeSecurity {
        attrs: WindowsSecurityAttributes {
            n_length: size_of::<WindowsSecurityAttributes>() as u32,
            lp_security_descriptor: sd,
            b_inherit_handle: 0,
        },
        descriptor: sd,
    })
}

#[cfg(windows)]
fn create_worker_auth_named_pipe() -> Result<WindowsAuthNamedPipe> {
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::{FromRawHandle, OwnedHandle, RawHandle};

    // SAFETY: kernel32 named-pipe create.
    unsafe extern "system" {
        fn CreateNamedPipeW(
            lp_name: *const u16,
            dw_open_mode: u32,
            dw_pipe_mode: u32,
            n_max_instances: u32,
            n_out_buffer_size: u32,
            n_in_buffer_size: u32,
            n_default_time_out: u32,
            lp_security_attributes: *mut WindowsSecurityAttributes,
        ) -> RawHandle;
    }
    const PIPE_ACCESS_OUTBOUND: u32 = 0x0000_0002;
    const FILE_FLAG_FIRST_PIPE_INSTANCE: u32 = 0x0008_0000;
    const FILE_FLAG_OVERLAPPED: u32 = 0x4000_0000;
    const PIPE_TYPE_BYTE: u32 = 0x0000_0000;
    const PIPE_WAIT: u32 = 0x0000_0000;
    const PIPE_REJECT_REMOTE_CLIENTS: u32 = 0x0000_0008;
    const INVALID_HANDLE_VALUE: isize = -1;

    let mut rand = [0u8; 16];
    getrandom::getrandom(&mut rand)
        .map_err(|err| Error::Io(std::io::Error::other(format!("getrandom failed: {err}"))))?;
    let mut hex = String::with_capacity(32);
    let mut index = 0usize;
    while index < rand.len() {
        let Some(byte) = rand.get(index) else {
            break;
        };
        index = index.saturating_add(1);
        hex.push_str(&format!("{byte:02x}"));
    }
    let pipe_name = format!(
        r"\\.\pipe\lovelacer-auth-{}-{hex}",
        current_supervisor_pid_u32()
    );
    let wide: Vec<u16> = std::ffi::OsStr::new(&pipe_name)
        .encode_wide()
        .chain(core::iter::once(0))
        .collect();
    let mut security = windows_creator_only_pipe_security()?;
    // SAFETY: CreateNamedPipeW with a unique local pipe name + creator-only DACL.
    let server = unsafe {
        CreateNamedPipeW(
            wide.as_ptr(),
            PIPE_ACCESS_OUTBOUND | FILE_FLAG_FIRST_PIPE_INSTANCE | FILE_FLAG_OVERLAPPED,
            PIPE_TYPE_BYTE | PIPE_WAIT | PIPE_REJECT_REMOTE_CLIENTS,
            1,
            WORKER_AUTH_RECORD_LEN as u32,
            WORKER_AUTH_RECORD_LEN as u32,
            5_000,
            &mut security.attrs,
        )
    };
    drop(security);
    if server.is_null() || server as isize == INVALID_HANDLE_VALUE {
        return Err(Error::Io(std::io::Error::last_os_error()));
    }
    // SAFETY: server is a fresh named-pipe HANDLE we own.
    let server = unsafe { OwnedHandle::from_raw_handle(server) };
    Ok(WindowsAuthNamedPipe { pipe_name, server })
}

#[cfg(windows)]
fn finish_worker_auth_named_pipe(params: FinishAuthPipeParams) -> Result<()> {
    use std::os::windows::io::{AsRawHandle, RawHandle};

    #[repr(C)]
    struct Overlapped {
        internal: usize,
        internal_high: usize,
        offset: u32,
        offset_high: u32,
        h_event: RawHandle,
    }

    // SAFETY: kernel32 overlapped connect + write + client PID.
    unsafe extern "system" {
        fn CreateEventW(
            lp_event_attributes: *mut core::ffi::c_void,
            b_manual_reset: i32,
            b_initial_state: i32,
            lp_name: *const u16,
        ) -> RawHandle;
        fn ConnectNamedPipe(h_named_pipe: RawHandle, lp_overlapped: *mut Overlapped) -> i32;
        fn WaitForSingleObject(h_handle: RawHandle, dw_milliseconds: u32) -> u32;
        fn CancelIoEx(h_file: RawHandle, lp_overlapped: *mut Overlapped) -> i32;
        fn GetOverlappedResult(
            h_file: RawHandle,
            lp_overlapped: *mut Overlapped,
            lp_number_of_bytes_transferred: *mut u32,
            b_wait: i32,
        ) -> i32;
        fn GetNamedPipeClientProcessId(pipe: RawHandle, client_process_id: *mut u32) -> i32;
        fn WriteFile(
            h_file: RawHandle,
            lp_buffer: *const core::ffi::c_void,
            n_number_of_bytes_to_write: u32,
            lp_number_of_bytes_written: *mut u32,
            lp_overlapped: *mut Overlapped,
        ) -> i32;
        fn FlushFileBuffers(h_file: RawHandle) -> i32;
        fn GetLastError() -> u32;
        fn CloseHandle(h_object: RawHandle) -> i32;
    }
    const ERROR_PIPE_CONNECTED: u32 = 535;
    const ERROR_IO_PENDING: u32 = 997;
    const WAIT_OBJECT_0: u32 = 0;
    const WAIT_TIMEOUT: u32 = 0x0000_0102;
    const INVALID_HANDLE_VALUE: isize = -1;

    let auth = params.auth;
    let raw = auth.server.as_raw_handle();
    // SAFETY: auto-reset event for overlapped ConnectNamedPipe.
    let event = unsafe { CreateEventW(std::ptr::null_mut(), 0, 0, std::ptr::null()) };
    if event.is_null() || event as isize == INVALID_HANDLE_VALUE {
        return Err(Error::Io(std::io::Error::last_os_error()));
    }
    let mut overlapped = Overlapped {
        internal: 0,
        internal_high: 0,
        offset: 0,
        offset_high: 0,
        h_event: event,
    };
    // SAFETY: overlapped ConnectNamedPipe on the server end we created.
    let connected = unsafe { ConnectNamedPipe(raw, &mut overlapped) };
    if connected == 0 {
        // SAFETY: classify ConnectNamedPipe failure.
        let err = unsafe { GetLastError() };
        if err == ERROR_IO_PENDING {
            let timeout_ms = u32::try_from(AUTH_CONNECT_TIMEOUT.as_millis()).unwrap_or(5_000);
            // SAFETY: wait until the worker opens the pipe or the deadline hits.
            let wait = unsafe { WaitForSingleObject(event, timeout_ms) };
            if wait == WAIT_TIMEOUT {
                // SAFETY: cancel the pending connect so we can tear down.
                let _ = unsafe { CancelIoEx(raw, &mut overlapped) };
                let mut transferred = 0u32;
                // SAFETY: wait for the cancelled overlapped connect to finish.
                let _ = unsafe { GetOverlappedResult(raw, &mut overlapped, &mut transferred, 1) };
                // SAFETY: close the connect event after the timed-out wait.
                unsafe {
                    let _ = CloseHandle(event);
                }
                return Err(Error::Io(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "worker auth named-pipe connect timed out",
                )));
            }
            if wait != WAIT_OBJECT_0 {
                // SAFETY: cancel the pending connect so the stack OVERLAPPED
                // is not completed after this function returns.
                let _ = unsafe { CancelIoEx(raw, &mut overlapped) };
                let mut transferred = 0u32;
                // SAFETY: wait until the cancelled connect finishes.
                let _ = unsafe { GetOverlappedResult(raw, &mut overlapped, &mut transferred, 1) };
                // SAFETY: close the connect event after the failed wait.
                unsafe {
                    let _ = CloseHandle(event);
                }
                return Err(Error::Io(std::io::Error::last_os_error()));
            }
            let mut transferred = 0u32;
            // SAFETY: complete the overlapped connect.
            let done = unsafe { GetOverlappedResult(raw, &mut overlapped, &mut transferred, 0) };
            if done == 0 {
                // SAFETY: close the connect event after overlapped completion failed.
                unsafe {
                    let _ = CloseHandle(event);
                }
                return Err(Error::Io(std::io::Error::last_os_error()));
            }
        } else if err != ERROR_PIPE_CONNECTED {
            // SAFETY: close the connect event after ConnectNamedPipe failed.
            unsafe {
                let _ = CloseHandle(event);
            }
            return Err(Error::Io(std::io::Error::from_raw_os_error(err as i32)));
        }
    }
    // SAFETY: close the connect event after the pipe is connected.
    unsafe {
        let _ = CloseHandle(event);
    }

    let mut client_pid = 0u32;
    // SAFETY: bind the connected client to the worker we just spawned.
    let pid_ok = unsafe { GetNamedPipeClientProcessId(raw, &mut client_pid) };
    if pid_ok == 0 {
        return Err(Error::Io(std::io::Error::last_os_error()));
    }
    if client_pid != params.worker_pid {
        return Err(Error::Io(std::io::Error::other(format!(
            "auth named-pipe client pid {client_pid} != worker {}",
            params.worker_pid
        ))));
    }

    let token = fresh_nonzero_auth_token()?;
    let record = encode_auth_record(current_supervisor_pid_u32(), &token);
    // Overlapped pipe: WriteFile may complete synchronously with a NULL overlapped
    // only when the handle was opened without OVERLAPPED — use a sync event write.
    let mut write_ov = Overlapped {
        internal: 0,
        internal_high: 0,
        offset: 0,
        offset_high: 0,
        h_event: std::ptr::null_mut(),
    };
    // SAFETY: auto-reset event for overlapped WriteFile.
    let write_event = unsafe { CreateEventW(std::ptr::null_mut(), 0, 0, std::ptr::null()) };
    if write_event.is_null() || write_event as isize == INVALID_HANDLE_VALUE {
        return Err(Error::Io(std::io::Error::last_os_error()));
    }
    write_ov.h_event = write_event;
    let mut written = 0u32;
    // SAFETY: WriteFile of the auth record to the connected named pipe.
    let ok = unsafe {
        WriteFile(
            raw,
            record.as_ptr().cast(),
            record.len() as u32,
            &mut written,
            &mut write_ov,
        )
    };
    if ok == 0 {
        // SAFETY: pending write?
        let err = unsafe { GetLastError() };
        if err != ERROR_IO_PENDING {
            // SAFETY: close the write event after a non-pending WriteFile error.
            unsafe {
                let _ = CloseHandle(write_event);
            }
            return Err(Error::Io(std::io::Error::from_raw_os_error(err as i32)));
        }
        // SAFETY: wait for the auth record write to finish.
        let wait = unsafe { WaitForSingleObject(write_event, 5_000) };
        if wait != WAIT_OBJECT_0 {
            // SAFETY: cancel the pending auth write so the stack OVERLAPPED
            // and record buffer are not used after this function returns.
            let _ = unsafe { CancelIoEx(raw, &mut write_ov) };
            let mut transferred = 0u32;
            // SAFETY: wait until the cancelled write finishes.
            let _ = unsafe { GetOverlappedResult(raw, &mut write_ov, &mut transferred, 1) };
            // SAFETY: close the write event after the timed-out write.
            unsafe {
                let _ = CloseHandle(write_event);
            }
            return Err(Error::Io(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "worker auth named-pipe write timed out",
            )));
        }
        // SAFETY: complete overlapped write and capture byte count.
        let done = unsafe { GetOverlappedResult(raw, &mut write_ov, &mut written, 0) };
        if done == 0 {
            // SAFETY: close the write event after overlapped completion failed.
            unsafe {
                let _ = CloseHandle(write_event);
            }
            return Err(Error::Io(std::io::Error::last_os_error()));
        }
    }
    // SAFETY: close the write event after the auth record write finished.
    unsafe {
        let _ = CloseHandle(write_event);
    }
    if written as usize != record.len() {
        return Err(Error::Io(std::io::Error::other(
            "worker auth named-pipe short write",
        )));
    }
    // SAFETY: flush so the worker sees the full record before we close (EOF).
    let flushed = unsafe { FlushFileBuffers(raw) };
    if flushed == 0 {
        return Err(Error::Io(std::io::Error::last_os_error()));
    }
    // Drop closes the server end → worker EOF after the record.
    drop(auth.server);
    Ok(())
}

#[cfg(windows)]
fn spawn_windows_worker_restricted(params: SpawnWindowsParams<'_>) -> Result<WindowsChild> {
    use std::mem::{size_of, size_of_val};
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::io::{FromRawHandle, OwnedHandle, RawHandle};

    #[repr(C)]
    struct StartupInfoExW {
        cb: u32,
        reserved: *mut u16,
        desktop: *mut u16,
        title: *mut u16,
        dw_x: u32,
        dw_y: u32,
        dw_x_size: u32,
        dw_y_size: u32,
        dw_x_count_chars: u32,
        dw_y_count_chars: u32,
        dw_fill_attribute: u32,
        dw_flags: u32,
        w_show_window: u16,
        cb_reserved2: u16,
        lp_reserved2: *mut u8,
        h_std_input: RawHandle,
        h_std_output: RawHandle,
        h_std_error: RawHandle,
        lp_attribute_list: *mut core::ffi::c_void,
    }

    #[repr(C)]
    struct ProcessInformation {
        h_process: RawHandle,
        h_thread: RawHandle,
        dw_process_id: u32,
        dw_thread_id: u32,
    }

    // SAFETY: kernel32 / CreateProcess extended-startup APIs.
    unsafe extern "system" {
        fn GetStdHandle(n_std_handle: u32) -> RawHandle;
        fn SetHandleInformation(h_object: RawHandle, dw_mask: u32, dw_flags: u32) -> i32;
        fn InitializeProcThreadAttributeList(
            lp_attribute_list: *mut core::ffi::c_void,
            dw_attribute_count: u32,
            dw_flags: u32,
            lp_size: *mut usize,
        ) -> i32;
        fn UpdateProcThreadAttribute(
            lp_attribute_list: *mut core::ffi::c_void,
            dw_flags: u32,
            attribute: usize,
            lp_value: *mut core::ffi::c_void,
            cb_size: usize,
            lp_previous_value: *mut core::ffi::c_void,
            lp_return_size: *mut usize,
        ) -> i32;
        fn DeleteProcThreadAttributeList(lp_attribute_list: *mut core::ffi::c_void);
        fn CreateProcessW(
            lp_application_name: *const u16,
            lp_command_line: *mut u16,
            lp_process_attributes: *mut core::ffi::c_void,
            lp_thread_attributes: *mut core::ffi::c_void,
            b_inherit_handles: i32,
            dw_creation_flags: u32,
            lp_environment: *mut core::ffi::c_void,
            lp_current_directory: *const u16,
            lp_startup_info: *mut StartupInfoExW,
            lp_process_information: *mut ProcessInformation,
        ) -> i32;
    }

    const STD_ERROR_HANDLE: u32 = 0xFFFF_FFF4; // (u32)-12
    const HANDLE_FLAG_INHERIT: u32 = 0x0000_0001;
    const STARTF_USESTDHANDLES: u32 = 0x0000_0100;
    const EXTENDED_STARTUPINFO_PRESENT: u32 = 0x0008_0000;
    const CREATE_UNICODE_ENVIRONMENT: u32 = 0x0000_0400;
    const CREATE_SUSPENDED: u32 = 0x0000_0004;
    const PROC_THREAD_ATTRIBUTE_HANDLE_LIST: usize = 0x0002_0002;
    const INVALID_HANDLE_VALUE: isize = -1;

    let job = create_windows_kill_on_close_job()?;

    // SAFETY: current process stderr for inheritance into the worker only.
    let stderr = unsafe { GetStdHandle(STD_ERROR_HANDLE) };
    if stderr.is_null() || stderr as isize == INVALID_HANDLE_VALUE {
        return Err(Error::Io(std::io::Error::other(
            "GetStdHandle(STD_ERROR) failed",
        )));
    }
    // SAFETY: mark stderr inheritable for HANDLE_LIST inclusion.
    let marked = unsafe { SetHandleInformation(stderr, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT) };
    if marked == 0 {
        return Err(Error::Io(std::io::Error::last_os_error()));
    }

    let mut attr_size = 0usize;
    // SAFETY: size query for one attribute (HANDLE_LIST).
    let _ =
        unsafe { InitializeProcThreadAttributeList(std::ptr::null_mut(), 1, 0, &mut attr_size) };
    if attr_size == 0 {
        return Err(Error::Io(std::io::Error::last_os_error()));
    }
    let mut attr_buf = vec![0u8; attr_size];
    // SAFETY: initialize attribute list into the sized buffer.
    let init_ok = unsafe {
        InitializeProcThreadAttributeList(attr_buf.as_mut_ptr().cast(), 1, 0, &mut attr_size)
    };
    if init_ok == 0 {
        return Err(Error::Io(std::io::Error::last_os_error()));
    }
    let mut handle_list: [RawHandle; 1] = [stderr];
    // SAFETY: restrict inheritance to stderr only (auth uses a named pipe).
    let upd_ok = unsafe {
        UpdateProcThreadAttribute(
            attr_buf.as_mut_ptr().cast(),
            0,
            PROC_THREAD_ATTRIBUTE_HANDLE_LIST,
            handle_list.as_mut_ptr().cast(),
            size_of_val(&handle_list),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    if upd_ok == 0 {
        // SAFETY: free attribute list on failure.
        unsafe { DeleteProcThreadAttributeList(attr_buf.as_mut_ptr().cast()) };
        return Err(Error::Io(std::io::Error::last_os_error()));
    }

    let mut env_block = windows_worker_env_block(params.unit, params.auth_pipe);
    let app: Vec<u16> = params
        .exe
        .as_os_str()
        .encode_wide()
        .chain(core::iter::once(0))
        .collect();
    let mut cmd_line: Vec<u16> = {
        let mut s = Vec::new();
        s.push('"' as u16);
        s.extend(params.exe.as_os_str().encode_wide());
        s.push('"' as u16);
        s.push(0);
        s
    };

    // SAFETY: all-zero is a valid STARTUPINFOEXW before required fields are set.
    let mut si: StartupInfoExW = unsafe { std::mem::zeroed() };
    si.cb = size_of::<StartupInfoExW>() as u32;
    si.dw_flags = STARTF_USESTDHANDLES;
    si.h_std_input = std::ptr::null_mut();
    si.h_std_output = std::ptr::null_mut();
    si.h_std_error = stderr;
    si.lp_attribute_list = attr_buf.as_mut_ptr().cast();

    // SAFETY: all-zero is a valid PROCESS_INFORMATION before CreateProcessW fills it.
    let mut pi: ProcessInformation = unsafe { std::mem::zeroed() };
    // SAFETY: CreateProcessW with HANDLE_LIST + Unicode environment.
    let created = unsafe {
        CreateProcessW(
            app.as_ptr(),
            cmd_line.as_mut_ptr(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            1,
            EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT | CREATE_SUSPENDED,
            env_block.as_mut_ptr().cast(),
            std::ptr::null(),
            &mut si,
            &mut pi,
        )
    };
    // SAFETY: always delete the attribute list after CreateProcess returns.
    unsafe { DeleteProcThreadAttributeList(attr_buf.as_mut_ptr().cast()) };
    if created == 0 {
        return Err(Error::Io(std::io::Error::last_os_error()));
    }
    // SAFETY: process/thread HANDLE ownership transfers before job assign so
    // failure paths close them via OwnedHandle.
    let process = unsafe { OwnedHandle::from_raw_handle(pi.h_process) };
    // SAFETY: CreateProcessW returned a primary-thread HANDLE we now own.
    let thread = unsafe { OwnedHandle::from_raw_handle(pi.h_thread) };
    if let Err(err) = assign_and_resume_windows_worker(AssignResumeParams {
        job: &job,
        process: &process,
        thread: &thread,
    }) {
        let mut child = WindowsChild {
            process,
            job,
            pid: pi.dw_process_id,
        };
        let _ = windows_child_kill(&mut child);
        return Err(err);
    }
    drop(thread);
    Ok(WindowsChild {
        process,
        job,
        pid: pi.dw_process_id,
    })
}

/// Job that kills every assigned process when the last handle closes.
#[cfg(windows)]
fn create_windows_kill_on_close_job() -> Result<std::os::windows::io::OwnedHandle> {
    use std::mem::size_of;
    use std::os::windows::io::{FromRawHandle, OwnedHandle, RawHandle};

    #[repr(C)]
    struct JobObjectBasicLimitInformation {
        per_process_user_time_limit: i64,
        per_job_user_time_limit: i64,
        limit_flags: u32,
        minimum_working_set_size: usize,
        maximum_working_set_size: usize,
        active_process_limit: u32,
        affinity: usize,
        priority_class: u32,
        scheduling_class: u32,
    }

    #[repr(C)]
    struct IoCounters {
        read_operation_count: u64,
        write_operation_count: u64,
        other_operation_count: u64,
        read_transfer_count: u64,
        write_transfer_count: u64,
        other_transfer_count: u64,
    }

    #[repr(C)]
    struct JobObjectExtendedLimitInformation {
        basic: JobObjectBasicLimitInformation,
        io: IoCounters,
        process_memory_limit: usize,
        job_memory_limit: usize,
        peak_process_memory_used: usize,
        peak_job_memory_used: usize,
    }

    // SAFETY: kernel32 job-object APIs.
    unsafe extern "system" {
        fn CreateJobObjectW(
            lp_job_attributes: *mut core::ffi::c_void,
            lp_name: *const u16,
        ) -> RawHandle;
        fn SetInformationJobObject(
            h_job: RawHandle,
            job_object_information_class: i32,
            lp_job_object_information: *mut core::ffi::c_void,
            cb_job_object_information_length: u32,
        ) -> i32;
        fn CloseHandle(h_object: RawHandle) -> i32;
    }

    const JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE: u32 = 0x0000_2000;
    const JOB_OBJECT_EXTENDED_LIMIT_INFORMATION: i32 = 9;

    // SAFETY: unnamed job owned by this supervisor.
    let raw = unsafe { CreateJobObjectW(std::ptr::null_mut(), std::ptr::null()) };
    if raw.is_null() {
        return Err(Error::Io(std::io::Error::last_os_error()));
    }
    // SAFETY: all-zero is a valid initial extended job limit record.
    let mut info: JobObjectExtendedLimitInformation = unsafe { std::mem::zeroed() };
    info.basic.limit_flags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
    // SAFETY: extended limit info sized to the Windows struct.
    let set_ok = unsafe {
        SetInformationJobObject(
            raw,
            JOB_OBJECT_EXTENDED_LIMIT_INFORMATION,
            std::ptr::from_mut(&mut info).cast(),
            size_of::<JobObjectExtendedLimitInformation>() as u32,
        )
    };
    if set_ok == 0 {
        let err = std::io::Error::last_os_error();
        // SAFETY: close the job HANDLE we created.
        unsafe {
            let _ = CloseHandle(raw);
        }
        return Err(Error::Io(err));
    }
    // SAFETY: job HANDLE ownership transfers to OwnedHandle.
    Ok(unsafe { OwnedHandle::from_raw_handle(raw) })
}

#[cfg(windows)]
struct AssignResumeParams<'a> {
    job: &'a std::os::windows::io::OwnedHandle,
    process: &'a std::os::windows::io::OwnedHandle,
    thread: &'a std::os::windows::io::OwnedHandle,
}

#[cfg(windows)]
fn assign_and_resume_windows_worker(params: AssignResumeParams<'_>) -> Result<()> {
    use std::os::windows::io::AsRawHandle;
    let AssignResumeParams {
        job,
        process,
        thread,
    } = params;

    // SAFETY: AssignProcessToJobObject / ResumeThread on the suspended worker.
    unsafe extern "system" {
        fn AssignProcessToJobObject(
            h_job: *mut core::ffi::c_void,
            h_process: *mut core::ffi::c_void,
        ) -> i32;
        fn ResumeThread(h_thread: *mut core::ffi::c_void) -> u32;
    }

    // SAFETY: worker is still suspended, so it cannot spawn outside the job.
    let assigned =
        unsafe { AssignProcessToJobObject(job.as_raw_handle(), process.as_raw_handle()) };
    if assigned == 0 {
        return Err(Error::Io(std::io::Error::last_os_error()));
    }
    // SAFETY: resume the primary thread after job assignment.
    let resumed = unsafe { ResumeThread(thread.as_raw_handle()) };
    if resumed == u32::MAX {
        return Err(Error::Io(std::io::Error::last_os_error()));
    }
    Ok(())
}

#[cfg(windows)]
fn terminate_windows_job(child: &WindowsChild) -> Result<()> {
    use std::os::windows::io::AsRawHandle;

    // SAFETY: TerminateJobObject on the worker containment job.
    unsafe extern "system" {
        fn TerminateJobObject(h_job: *mut core::ffi::c_void, u_exit_code: u32) -> i32;
    }
    // SAFETY: kill every process still in the worker job.
    let ok = unsafe { TerminateJobObject(child.job.as_raw_handle(), 1) };
    if ok == 0 {
        return Err(Error::Io(std::io::Error::last_os_error()));
    }
    Ok(())
}

#[cfg(windows)]
fn windows_worker_env_block(unit: &str, auth_pipe: &str) -> Vec<u16> {
    use std::collections::BTreeMap;
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStrExt;

    let mut map: BTreeMap<OsString, OsString> = BTreeMap::new();
    for (key, value) in std::env::vars_os() {
        map.insert(key, value);
    }
    map.insert(OsString::from(WORKER_ENV), OsString::from(unit));
    map.insert(
        OsString::from(WORKER_AUTH_HANDLE_ENV),
        OsString::from(auth_pipe),
    );

    let mut block: Vec<u16> = Vec::new();
    for (key, value) in map {
        block.extend(key.encode_wide());
        block.push(b'=' as u16);
        block.extend(value.encode_wide());
        block.push(0);
    }
    block.push(0);
    block
}

#[cfg(windows)]
struct WindowsHangWaitParams<'a> {
    child: &'a mut WindowsChild,
    hang_timeout: Duration,
    kill_grace: Duration,
}

#[cfg(windows)]
fn wait_windows_child_with_hang_policy(params: WindowsHangWaitParams<'_>) -> Result<WaitOutcome> {
    let WindowsHangWaitParams {
        child,
        hang_timeout,
        kill_grace,
    } = params;
    if hang_timeout.is_zero() {
        let status = windows_child_wait(child)?;
        return Ok(WaitOutcome::Exited(status));
    }
    let deadline = Instant::now() + hang_timeout;
    let max_iters = poll_iter_bound(hang_timeout);
    let mut iters = 0u32;
    while iters < max_iters {
        iters = iters.saturating_add(1);
        if let Some(status) = windows_child_try_wait(child)? {
            return Ok(WaitOutcome::Exited(status));
        }
        if Instant::now() >= deadline {
            force_kill_windows_child(child, kill_grace)?;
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
    if Instant::now() < deadline {
        if let Some(status) = windows_child_try_wait(child)? {
            return Ok(WaitOutcome::Exited(status));
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if !remaining.is_zero() {
            thread::sleep(remaining);
        }
        if let Some(status) = windows_child_try_wait(child)? {
            return Ok(WaitOutcome::Exited(status));
        }
    }
    force_kill_windows_child(child, kill_grace)?;
    Ok(WaitOutcome::Hung)
}

#[cfg(windows)]
fn force_kill_windows_child(child: &mut WindowsChild, kill_grace: Duration) -> Result<()> {
    windows_child_kill(child)?;
    if !kill_grace.is_zero() {
        let deadline = Instant::now() + kill_grace;
        let max_grace = poll_iter_bound(kill_grace);
        let mut grace_iters = 0u32;
        while grace_iters < max_grace {
            grace_iters = grace_iters.saturating_add(1);
            if windows_child_try_wait(child)?.is_some() {
                return Ok(());
            }
            if Instant::now() >= deadline {
                break;
            }
            thread::sleep(HANG_POLL_SLICE);
        }
    }
    windows_child_kill(child)?;
    let _ = windows_child_wait(child)?;
    Ok(())
}

#[cfg(windows)]
fn windows_child_try_wait(child: &mut WindowsChild) -> Result<Option<ExitStatus>> {
    use std::os::windows::io::AsRawHandle;
    use std::os::windows::process::ExitStatusExt;

    // SAFETY: WaitForSingleObject / GetExitCodeProcess on our process HANDLE.
    unsafe extern "system" {
        fn WaitForSingleObject(h_handle: *mut core::ffi::c_void, dw_milliseconds: u32) -> u32;
        fn GetExitCodeProcess(h_process: *mut core::ffi::c_void, lp_exit_code: *mut u32) -> i32;
    }
    const WAIT_OBJECT_0: u32 = 0;
    const WAIT_TIMEOUT: u32 = 0x0000_0102;

    let handle = child.process.as_raw_handle();
    // SAFETY: zero-timeout poll.
    let wait = unsafe { WaitForSingleObject(handle, 0) };
    if wait == WAIT_TIMEOUT {
        return Ok(None);
    }
    if wait != WAIT_OBJECT_0 {
        return Err(Error::Io(std::io::Error::last_os_error()));
    }
    let mut code = 0u32;
    // SAFETY: WaitForSingleObject signaled — process has exited. Do not treat
    // exit code 259 as STILL_ACTIVE; that value is a valid worker status.
    let ok = unsafe { GetExitCodeProcess(handle, &mut code) };
    if ok == 0 {
        return Err(Error::Io(std::io::Error::last_os_error()));
    }
    Ok(Some(ExitStatus::from_raw(code)))
}

#[cfg(windows)]
fn windows_child_wait(child: &mut WindowsChild) -> Result<ExitStatus> {
    use std::os::windows::io::AsRawHandle;
    use std::os::windows::process::ExitStatusExt;

    // SAFETY: WaitForSingleObject / GetExitCodeProcess.
    unsafe extern "system" {
        fn WaitForSingleObject(h_handle: *mut core::ffi::c_void, dw_milliseconds: u32) -> u32;
        fn GetExitCodeProcess(h_process: *mut core::ffi::c_void, lp_exit_code: *mut u32) -> i32;
    }
    const WAIT_OBJECT_0: u32 = 0;
    const INFINITE: u32 = 0xFFFF_FFFF;

    let handle = child.process.as_raw_handle();
    // SAFETY: block until the worker exits.
    let wait = unsafe { WaitForSingleObject(handle, INFINITE) };
    if wait != WAIT_OBJECT_0 {
        return Err(Error::Io(std::io::Error::last_os_error()));
    }
    let mut code = 0u32;
    // SAFETY: process has exited.
    let ok = unsafe { GetExitCodeProcess(handle, &mut code) };
    if ok == 0 {
        return Err(Error::Io(std::io::Error::last_os_error()));
    }
    Ok(ExitStatus::from_raw(code))
}

#[cfg(windows)]
fn windows_child_kill(child: &mut WindowsChild) -> Result<()> {
    use std::os::windows::io::AsRawHandle;

    // Job terminate reaps assigned descendants. An empty job also succeeds, so
    // a CREATE_SUSPENDED worker that was never assigned still needs
    // TerminateProcess.
    terminate_windows_job(child)?;
    if windows_child_try_wait(child)?.is_some() {
        return Ok(());
    }

    // SAFETY: TerminateProcess on the worker process HANDLE.
    unsafe extern "system" {
        fn TerminateProcess(h_process: *mut core::ffi::c_void, u_exit_code: u32) -> i32;
    }
    let handle = child.process.as_raw_handle();
    // SAFETY: force-kill hung or unassigned worker.
    let ok = unsafe { TerminateProcess(handle, 1) };
    if ok == 0 {
        return Err(Error::Io(std::io::Error::last_os_error()));
    }
    Ok(())
}

#[cfg(unix)]
fn write_worker_auth_pipe() -> Result<OwnedFd> {
    // Reader stays CLOEXEC until the worker child's pre_exec clears it.
    let (reader, writer) = unix_pipe()?;
    let token = fresh_nonzero_auth_token()?;
    let record = encode_auth_record(current_supervisor_pid_u32(), &token);
    {
        let mut out = std::fs::File::from(writer);
        out.write_all(&record).map_err(Error::Io)?;
        out.flush().map_err(Error::Io)?;
    }
    Ok(reader)
}

#[cfg(unix)]
fn terminate_unix(child: &mut Child, params: KillChildParams<'_>) -> Result<()> {
    let pid = child.id() as libc::pid_t;
    // Observe exit without reaping so the leader PID stays pinned while we
    // SIGKILL remaining members of the spawn-time process group.
    match unix_waitid_child_state(pid)? {
        UnixChildState::Exited => {
            pin_unix_worker_for_reap(params.tracker, pid);
            let _ = child.wait();
            params.tracker.reap_descendants();
            return Ok(());
        }
        UnixChildState::NotOurs => {
            params.tracker.mark_dead();
            params.tracker.reap_descendants();
            let _ = child.try_wait().map_err(Error::Io)?;
            return Ok(());
        }
        UnixChildState::Running => {
            params.tracker.refresh();
        }
    }

    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        if let Some(fd) = params.pidfd
            && terminate_linux_pidfd(LinuxPidfdKill {
                child,
                kill_grace: params.kill_grace,
                pidfd: fd,
                tracker: params.tracker,
            })?
        {
            params.tracker.reap_descendants();
            return Ok(());
        }
    }

    // An unreaped child PID cannot be reused. waitid ownership is enough to
    // signal; a missing start tick must not skip hang-kill and report success.
    match unix_waitid_child_state(pid)? {
        UnixChildState::Exited => {
            pin_unix_worker_for_reap(params.tracker, pid);
            let _ = child.wait();
            params.tracker.reap_descendants();
            return Ok(());
        }
        UnixChildState::NotOurs => {
            params.tracker.mark_dead();
            params.tracker.reap_descendants();
            let _ = child.try_wait().map_err(Error::Io)?;
            return Ok(());
        }
        UnixChildState::Running => {}
    }
    if let Some(expected) = params.start_tick
        && let Some(got) = unix_pid_start_tick(pid)
        && got != expected
    {
        return Err(Error::Internal(
            "hang-kill refused: worker start tick changed while unreaped".into(),
        ));
    }
    // Signal the spawn process group and the unreaped leader. A worker that
    // called `setsid` is no longer in that group.
    signal_worker_process_group(pid, libc::SIGTERM);
    signal_unreaped_worker(pid, libc::SIGTERM);

    let grace_deadline = Instant::now() + params.kill_grace;
    let max_grace = poll_iter_bound(params.kill_grace);
    let mut grace_iters = 0u32;
    while grace_iters < max_grace {
        grace_iters = grace_iters.saturating_add(1);
        match unix_waitid_child_state(pid)? {
            UnixChildState::Exited => {
                pin_unix_worker_for_reap(params.tracker, pid);
                let _ = child.wait();
                params.tracker.reap_descendants();
                return Ok(());
            }
            UnixChildState::NotOurs => {
                params.tracker.mark_dead();
                params.tracker.reap_descendants();
                let _ = child.try_wait().map_err(Error::Io)?;
                return Ok(());
            }
            UnixChildState::Running => {
                params.tracker.refresh();
            }
        }
        if Instant::now() >= grace_deadline {
            break;
        }
        thread::sleep(HANG_POLL_SLICE);
    }

    match unix_waitid_child_state(pid)? {
        UnixChildState::Exited => {
            pin_unix_worker_for_reap(params.tracker, pid);
            let _ = child.wait();
            params.tracker.reap_descendants();
            return Ok(());
        }
        UnixChildState::NotOurs => {
            params.tracker.mark_dead();
            params.tracker.reap_descendants();
            let _ = child.try_wait().map_err(Error::Io)?;
            return Ok(());
        }
        UnixChildState::Running => {}
    }
    if unix_waitid_child_state(pid)? == UnixChildState::Running {
        signal_worker_process_group(pid, libc::SIGKILL);
        signal_unreaped_worker(pid, libc::SIGKILL);
    }
    params.tracker.refresh();
    params.tracker.mark_dead();
    params.tracker.reap_descendants();
    let _ = child.wait();
    params.tracker.reap_descendants();
    Ok(())
}

/// Record remaining descendants while the worker PID is still pinned, then
/// stop further process-tree walks before the PID can be reused.
#[cfg(unix)]
fn pin_unix_worker_for_reap(tracker: &DescendantTracker, pid: libc::pid_t) {
    tracker.refresh();
    tracker.mark_dead();
    tracker.reap_descendants();
    signal_worker_process_group(pid, libc::SIGKILL);
    signal_unreaped_worker(pid, libc::SIGKILL);
}

/// Inherited by the worker and its descendants so the supervisor can reap
/// processes that left the spawn process group.
#[cfg(unix)]
const WORKER_SPAWN_TOKEN_ENV: &str = "LOVELACER_WORKER_TOKEN";

/// Bound on descendant / process-table scans (Power of 10). Hitting the bound
/// fails closed instead of skipping unseen processes.
#[cfg(unix)]
const MAX_DESCENDANT_SCAN: usize = 1_048_576;

#[cfg(unix)]
struct RecordedPid {
    pid: libc::pid_t,
    tick: u64,
}

#[cfg(unix)]
#[derive(Clone, Copy)]
struct SeenPid {
    pid: libc::pid_t,
    tick: u64,
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
struct ObservedPid {
    pid: libc::pid_t,
    tick: u64,
    parent: libc::pid_t,
}

#[cfg(unix)]
struct DescendantTrackerNew {
    worker: libc::pid_t,
    worker_tick: Option<u64>,
    token: String,
    notify_dev: u64,
    notify_ino: u64,
}

#[cfg(unix)]
struct DescendantTracker {
    worker: libc::pid_t,
    worker_tick: Option<u64>,
    token: String,
    notify_dev: u64,
    notify_ino: u64,
    live: AtomicBool,
    scan_failed: AtomicBool,
    notify_failed: AtomicBool,
    contain_failed: AtomicBool,
    scan_gate: Mutex<()>,
    recorded: Mutex<Vec<(libc::pid_t, u64)>>,
    seen: Mutex<Vec<(libc::pid_t, u64)>>,
}

#[cfg(unix)]
impl DescendantTracker {
    fn new(params: DescendantTrackerNew) -> Self {
        Self {
            worker: params.worker,
            worker_tick: params.worker_tick,
            token: params.token,
            notify_dev: params.notify_dev,
            notify_ino: params.notify_ino,
            live: AtomicBool::new(true),
            scan_failed: AtomicBool::new(false),
            notify_failed: AtomicBool::new(false),
            contain_failed: AtomicBool::new(false),
            scan_gate: Mutex::new(()),
            recorded: Mutex::new(Vec::new()),
            seen: Mutex::new(Vec::new()),
        }
    }

    fn refresh(&self) {
        let _gate = self
            .scan_gate
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if !self.live.load(Ordering::SeqCst) {
            return;
        }
        // A reused worker PID must not pull an unrelated process tree into the
        // recorded descendant set. An unreadable tick is not treated as reuse
        // while waitid still reports this PID as our child. If the spawn-time
        // tick was never captured, waitid ownership is required before a walk.
        let worker_walk = if let Some(expected) = self.worker_tick {
            match unix_pid_start_tick(self.worker) {
                Some(got) if got != expected => false,
                Some(_) => true,
                None => unix_waitid_owns_child(self.worker),
            }
        } else {
            unix_waitid_owns_child(self.worker)
        };
        if !worker_walk {
            let mut recorded = self
                .recorded
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            self.record_spawn_marker_holders(&mut recorded);
            self.record_live_recorded_children(&mut recorded);
            return;
        }
        let Ok(descendants) = unix_descendant_pids(self.worker) else {
            self.scan_failed.store(true, Ordering::SeqCst);
            return;
        };
        let mut recorded = self
            .recorded
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut index = 0usize;
        while index < descendants.len() {
            if recorded.len() >= MAX_DESCENDANT_SCAN {
                self.scan_failed.store(true, Ordering::SeqCst);
                return;
            }
            let Some(&pid) = descendants.get(index) else {
                break;
            };
            index = index.saturating_add(1);
            if !unix_pid_is_descendant_of(UnixAncestry {
                pid,
                root: self.worker,
            }) {
                continue;
            }
            if let Some(tick) = unix_pid_start_tick_retry(pid) {
                self.remember_seen(SeenPid { pid, tick });
            }
            let Some(tick) = unix_pid_start_tick_retry(pid) else {
                // A live descendant with an unreadable start tick cannot be
                // killed safely later; fail containment closed.
                if unix_pid_still_listed(pid) {
                    self.scan_failed.store(true, Ordering::SeqCst);
                }
                continue;
            };
            if recorded
                .iter()
                .any(|&(seen, seen_tick)| seen == pid && seen_tick == tick)
            {
                continue;
            }
            recorded.push((pid, tick));
        }
        self.record_spawn_marker_holders(&mut recorded);
        self.record_live_recorded_children(&mut recorded);
    }

    fn record_spawn_marker_holders(&self, recorded: &mut Vec<(libc::pid_t, u64)>) {
        let Ok(table) = unix_process_table() else {
            self.scan_failed.store(true, Ordering::SeqCst);
            return;
        };
        let Ok(self_pid) = libc::pid_t::try_from(std::process::id()) else {
            self.scan_failed.store(true, Ordering::SeqCst);
            return;
        };
        let mut index = 0usize;
        while index < table.len() && index < MAX_DESCENDANT_SCAN {
            let Some(&(pid, _)) = table.get(index) else {
                break;
            };
            index = index.saturating_add(1);
            if pid <= 1 || pid == self_pid {
                continue;
            }
            if pid == self.worker && self.worker_identity_live() {
                continue;
            }
            let marked = unix_pid_has_spawn_token(pid, &self.token)
                || unix_pid_holds_notify_pipe(NotifyPipeId {
                    pid,
                    dev: self.notify_dev,
                    ino: self.notify_ino,
                });
            if !marked {
                let ppid = table
                    .iter()
                    .find(|(seen, _)| *seen == pid)
                    .map(|(_, parent)| *parent)
                    .unwrap_or(-1);
                if descendant_marker_uninspectable_with_recorded(
                    IdentityScanPid {
                        tracker: self,
                        pid,
                        ppid,
                        table: table.as_slice(),
                    },
                    recorded.as_slice(),
                ) {
                    self.scan_failed.store(true, Ordering::SeqCst);
                    return;
                }
                continue;
            }
            if recorded.len() >= MAX_DESCENDANT_SCAN {
                self.scan_failed.store(true, Ordering::SeqCst);
                return;
            }
            let Some(tick) = unix_pid_start_tick_retry(pid) else {
                if unix_pid_still_listed(pid) {
                    self.scan_failed.store(true, Ordering::SeqCst);
                }
                continue;
            };
            if recorded
                .iter()
                .any(|&(seen, seen_tick)| seen == pid && seen_tick == tick)
            {
                continue;
            }
            recorded.push((pid, tick));
        }
    }

    fn record_live_recorded_children(&self, recorded: &mut Vec<(libc::pid_t, u64)>) {
        let mut rounds = 0usize;
        while rounds < 32 {
            rounds = rounds.saturating_add(1);
            let before = recorded.len();
            self.record_live_recorded_children_once(recorded);
            if recorded.len() == before {
                return;
            }
        }
        self.scan_failed.store(true, Ordering::SeqCst);
    }

    fn record_live_recorded_children_once(&self, recorded: &mut Vec<(libc::pid_t, u64)>) {
        let snapshot = recorded.clone();
        let mut index = 0usize;
        while index < snapshot.len() {
            let Some(&(parent, parent_tick)) = snapshot.get(index) else {
                break;
            };
            index = index.saturating_add(1);
            if unix_pid_start_tick_retry(parent) != Some(parent_tick) {
                continue;
            }
            let Ok(children) = unix_descendant_pids(parent) else {
                self.scan_failed.store(true, Ordering::SeqCst);
                return;
            };
            if unix_pid_start_tick_retry(parent) != Some(parent_tick) {
                continue;
            }
            let mut child_index = 0usize;
            while child_index < children.len() {
                let Some(&pid) = children.get(child_index) else {
                    break;
                };
                child_index = child_index.saturating_add(1);
                if recorded.len() >= MAX_DESCENDANT_SCAN {
                    self.scan_failed.store(true, Ordering::SeqCst);
                    return;
                }
                if unix_pid_ppid(pid) != Some(parent)
                    && !unix_pid_is_descendant_of(UnixAncestry { pid, root: parent })
                {
                    continue;
                }
                let Some(tick) = unix_pid_start_tick_retry(pid) else {
                    if unix_pid_still_listed(pid) {
                        self.scan_failed.store(true, Ordering::SeqCst);
                    }
                    continue;
                };
                self.remember_seen(SeenPid { pid, tick });
                if recorded
                    .iter()
                    .any(|&(seen, seen_tick)| seen == pid && seen_tick == tick)
                {
                    continue;
                }
                recorded.push((pid, tick));
            }
        }
    }

    fn worker_identity_live(&self) -> bool {
        match (self.worker_tick, unix_pid_start_tick_retry(self.worker)) {
            (Some(expected), Some(got)) => expected == got,
            _ => self.live.load(Ordering::SeqCst) && unix_waitid_owns_child(self.worker),
        }
    }

    #[cfg(any(target_os = "macos", target_os = "ios"))]
    fn observed_parent_trusted(&self, parent: libc::pid_t) -> bool {
        if parent == self.worker {
            return self.worker_identity_live() || unix_waitid_owns_child(parent);
        }
        let recorded = self
            .recorded
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        recorded
            .iter()
            .any(|&(pid, tick)| pid == parent && unix_pid_start_tick_retry(parent) == Some(tick))
    }

    fn spawn_member(&self, pid: libc::pid_t) -> bool {
        if unix_pid_holds_notify_pipe(NotifyPipeId {
            pid,
            dev: self.notify_dev,
            ino: self.notify_ino,
        }) {
            return true;
        }
        if unix_pid_has_spawn_token(pid, &self.token) {
            return true;
        }
        self.worker_identity_live()
            && unix_pid_is_descendant_of(UnixAncestry {
                pid,
                root: self.worker,
            })
    }

    fn remember_seen(&self, seen_pid: SeenPid) {
        let SeenPid { pid, tick } = seen_pid;
        let mut seen = self
            .seen
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if seen.len() >= MAX_DESCENDANT_SCAN {
            self.scan_failed.store(true, Ordering::SeqCst);
            return;
        }
        if !seen
            .iter()
            .any(|&(seen_pid, seen_tick)| seen_pid == pid && seen_tick == tick)
        {
            seen.push((pid, tick));
        }
    }

    fn was_seen(&self, seen_pid: SeenPid) -> bool {
        let SeenPid { pid, tick } = seen_pid;
        self.seen
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .iter()
            .any(|&(seen_pid, seen_tick)| seen_pid == pid && seen_tick == tick)
    }

    fn mark_dead(&self) {
        let _gate = self
            .scan_gate
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        self.live.store(false, Ordering::SeqCst);
    }

    fn record_pid(&self, rec: RecordedPid) {
        let RecordedPid { pid, tick } = rec;
        let Ok(self_pid) = libc::pid_t::try_from(std::process::id()) else {
            return;
        };
        if pid <= 1 || pid == self_pid {
            return;
        }
        if pid == self.worker && self.worker_identity_live() {
            return;
        }
        // The worker keeps the notify write FD, so a record is not trusted on
        // pid/tick alone. Require a spawn marker, live ancestry, or a PID this
        // spawn already observed as a worker descendant before markers dropped.
        if tick != 0 && unix_pid_start_tick_retry(pid) != Some(tick) {
            return;
        }
        let tick = if tick == 0 {
            // Non-Linux atfork hooks send pid only; sample the live tick here
            // after membership is confirmed, so a reused PID is not recorded.
            match unix_pid_start_tick_retry(pid) {
                Some(sampled)
                    if self.spawn_member(pid) || self.was_seen(SeenPid { pid, tick: sampled }) =>
                {
                    sampled
                }
                _ => return,
            }
        } else {
            tick
        };
        // The worker keeps the notify write FD, so a record is not trusted on
        // pid/tick alone. Require a spawn marker, live ancestry, or the same
        // pid/tick pair this spawn already observed as a worker descendant.
        if !self.spawn_member(pid) && !self.was_seen(SeenPid { pid, tick }) {
            return;
        }
        let mut recorded = self
            .recorded
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if recorded.len() >= MAX_DESCENDANT_SCAN {
            self.scan_failed.store(true, Ordering::SeqCst);
            return;
        }
        if recorded
            .iter()
            .any(|&(seen, seen_tick)| seen == pid && seen_tick == tick)
        {
            return;
        }
        recorded.push((pid, tick));
    }

    /// Record a pid observed as a child of a tracked parent at fork time.
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    fn record_observed_pid(&self, rec: ObservedPid) {
        let ObservedPid { pid, tick, parent } = rec;
        let Ok(self_pid) = libc::pid_t::try_from(std::process::id()) else {
            return;
        };
        if pid <= 1 || pid == self_pid || tick == 0 {
            return;
        }
        if unix_pid_start_tick_retry(pid) != Some(tick) {
            return;
        }
        // The listed child must still be a child of the trusted parent. A
        // recycled PID fails this check even if a fresh tick was sampled.
        if unix_pid_ppid(pid) != Some(parent) {
            return;
        }
        if !self.observed_parent_trusted(parent) {
            return;
        }
        self.remember_seen(SeenPid { pid, tick });
        let mut recorded = self
            .recorded
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if recorded.len() >= MAX_DESCENDANT_SCAN {
            self.scan_failed.store(true, Ordering::SeqCst);
            return;
        }
        if recorded
            .iter()
            .any(|&(seen, seen_tick)| seen == pid && seen_tick == tick)
        {
            return;
        }
        recorded.push((pid, tick));
    }

    fn reap_descendants(&self) {
        // After the worker PID can be reused, only kill descendants already
        // recorded with a matching start tick, plus token holders.
        let recorded = self
            .recorded
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        let mut index = 0usize;
        while index < recorded.len() {
            let Some(&(pid, tick)) = recorded.get(index) else {
                break;
            };
            index = index.saturating_add(1);
            if recorded_descendant_still_live(RecordedDescendant {
                pid,
                tick,
                token: &self.token,
            }) {
                kill_recorded_descendant(pid, tick);
                reap_if_adopted_child(pid, Some(tick));
            }
        }
        if kill_pids_with_spawn_token(&self.token).is_err() {
            self.scan_failed.store(true, Ordering::SeqCst);
        }
        if kill_pids_holding_notify(NotifyPipeId {
            pid: self.worker,
            dev: self.notify_dev,
            ino: self.notify_ino,
        })
        .is_err()
        {
            self.scan_failed.store(true, Ordering::SeqCst);
        }
    }

    fn containment_result(&self) -> Result<()> {
        if self.notify_failed.load(Ordering::SeqCst) {
            return Err(Error::Internal("descendant notify channel failed".into()));
        }
        if self.contain_failed.load(Ordering::SeqCst) {
            return Err(Error::Internal(
                "descendant containment kernel kill failed".into(),
            ));
        }
        // A transient earlier scan failure is not fatal if the final process
        // table walk succeeds and no descendant identity remains live.
        if unix_process_table().is_err() {
            return Err(Error::Internal("descendant containment scan failed".into()));
        }
        if self.scan_failed.load(Ordering::SeqCst) {
            self.reap_descendants();
            return Err(Error::Internal("descendant containment scan failed".into()));
        }
        if descendant_identity_still_live(self) {
            return Err(Error::Internal(
                "descendant containment left a live process".into(),
            ));
        }
        Ok(())
    }
}

#[cfg(unix)]
fn fresh_spawn_token() -> Result<String> {
    let mut raw = [0u8; 16];
    getrandom::getrandom(&mut raw)
        .map_err(|err| Error::Io(std::io::Error::other(format!("getrandom failed: {err}"))))?;
    let mut hex = String::with_capacity(32);
    let mut index = 0usize;
    while index < raw.len() {
        let Some(byte) = raw.get(index) else {
            break;
        };
        index = index.saturating_add(1);
        hex.push_str(&format!("{byte:02x}"));
    }
    Ok(hex)
}

#[cfg(unix)]
fn unix_descendant_pids(root: libc::pid_t) -> Result<Vec<libc::pid_t>> {
    let table = unix_process_table()?;
    let mut found = Vec::new();
    let mut frontier = vec![root];
    let mut depth = 0usize;
    while depth < 32 && !frontier.is_empty() && found.len() < MAX_DESCENDANT_SCAN {
        depth = depth.saturating_add(1);
        let mut next = Vec::new();
        let mut index = 0usize;
        while index < table.len() {
            let Some(&(pid, ppid)) = table.get(index) else {
                break;
            };
            index = index.saturating_add(1);
            if frontier.contains(&ppid) && pid != root && !found.contains(&pid) {
                found.push(pid);
                next.push(pid);
            }
        }
        frontier = next;
    }
    if !frontier.is_empty() || found.len() >= MAX_DESCENDANT_SCAN {
        return Err(Error::Internal(
            "descendant walk exceeded depth or scan bound".into(),
        ));
    }
    Ok(found)
}

#[cfg(unix)]
struct UnixAncestry {
    pid: libc::pid_t,
    root: libc::pid_t,
}

#[cfg(unix)]
fn unix_pid_is_descendant_of(params: UnixAncestry) -> bool {
    let mut current = params.pid;
    let mut depth = 0usize;
    while depth < 32 {
        depth = depth.saturating_add(1);
        if current == params.root {
            return true;
        }
        let Some(ppid) = unix_pid_ppid(current) else {
            return false;
        };
        if ppid <= 1 || ppid == current {
            return false;
        }
        current = ppid;
    }
    false
}

#[cfg(unix)]
#[derive(Clone, Copy)]
struct NotifyPipeId {
    pid: libc::pid_t,
    dev: u64,
    ino: u64,
}

#[cfg(unix)]
fn unix_fd_dev_ino(fd: &OwnedFd) -> Result<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;

    let cloned = fd.try_clone().map_err(Error::Io)?;
    let meta = std::fs::File::from(cloned).metadata().map_err(Error::Io)?;
    Ok((meta.dev(), meta.ino()))
}

#[cfg(any(
    target_os = "linux",
    target_os = "android",
    target_os = "freebsd",
    target_os = "dragonfly",
    target_os = "openbsd",
    target_os = "netbsd"
))]
fn unix_pid_holds_notify_pipe(params: NotifyPipeId) -> bool {
    let Ok(entries) = std::fs::read_dir(format!("/proc/{}/fd", params.pid)) else {
        return false;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(meta) = std::fs::metadata(&path) else {
            continue;
        };
        use std::os::unix::fs::MetadataExt;
        if meta.dev() == params.dev && meta.ino() == params.ino {
            return true;
        }
    }
    false
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
fn unix_pid_holds_notify_pipe(params: NotifyPipeId) -> bool {
    use std::mem::size_of;

    const PROC_PIDLISTFDS: i32 = 1;
    const PROC_PIDFDPIPEINFO: i32 = 6;
    const PROC_FDTYPE_PIPE: u32 = 6;
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct ProcFdInfo {
        proc_fd: i32,
        proc_fdtype: u32,
    }
    // SAFETY: proc_pidinfo / proc_pidfdinfo are the macOS fd-list interfaces.
    unsafe extern "C" {
        fn proc_pidinfo(
            pid: i32,
            flavor: i32,
            arg: u64,
            buffer: *mut core::ffi::c_void,
            buffersize: i32,
        ) -> i32;
        fn proc_pidfdinfo(
            pid: i32,
            fd: i32,
            flavor: i32,
            buffer: *mut core::ffi::c_void,
            buffersize: i32,
        ) -> i32;
    }
    // SAFETY: size probe for the target pid fd list.
    let needed = unsafe { proc_pidinfo(params.pid, PROC_PIDLISTFDS, 0, std::ptr::null_mut(), 0) };
    if needed <= 0 {
        return false;
    }
    let count = (needed as usize) / size_of::<ProcFdInfo>();
    if count == 0 || count > 4096 {
        return false;
    }
    let mut fds = vec![
        ProcFdInfo {
            proc_fd: 0,
            proc_fdtype: 0,
        };
        count
    ];
    let bytes = i32::try_from(fds.len().saturating_mul(size_of::<ProcFdInfo>())).unwrap_or(0);
    // SAFETY: buffer matches the allocated fd-info vector.
    let n = unsafe {
        proc_pidinfo(
            params.pid,
            PROC_PIDLISTFDS,
            0,
            fds.as_mut_ptr().cast(),
            bytes,
        )
    };
    if n <= 0 {
        return false;
    }
    let mut index = 0usize;
    let limit = (n as usize) / size_of::<ProcFdInfo>();
    while index < limit {
        let Some(info) = fds.get(index) else {
            break;
        };
        index = index.saturating_add(1);
        if info.proc_fdtype != PROC_FDTYPE_PIPE {
            continue;
        }
        let mut buf = [0u8; 1024];
        // SAFETY: pipe fd info for this pid/fd pair.
        let got = unsafe {
            proc_pidfdinfo(
                params.pid,
                info.proc_fd,
                PROC_PIDFDPIPEINFO,
                buf.as_mut_ptr().cast(),
                buf.len() as i32,
            )
        };
        if got < 144 {
            continue;
        }
        // pipe_info.pipe_stat.vst_dev / vst_ino sit at the start of vinfo_stat
        // after the pipe handle fields; offsets 24 and 32 match Darwin pipe_info.
        let Ok(dev_bytes) = buf[24..28].try_into() else {
            continue;
        };
        let Ok(ino_bytes) = buf[32..40].try_into() else {
            continue;
        };
        let dev = u64::from(u32::from_ne_bytes(dev_bytes));
        let ino = u64::from_ne_bytes(ino_bytes);
        if dev == params.dev && ino == params.ino {
            return true;
        }
    }
    false
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
fn macos_pid_fd_list_failed(pid: libc::pid_t) -> bool {
    const PROC_PIDLISTFDS: i32 = 1;
    // SAFETY: proc_pidinfo is the macOS fd-list interface.
    unsafe extern "C" {
        fn proc_pidinfo(
            pid: i32,
            flavor: i32,
            arg: u64,
            buffer: *mut core::ffi::c_void,
            buffersize: i32,
        ) -> i32;
    }
    if unix_pid_start_tick(pid).is_none() {
        return false;
    }
    // SAFETY: size probe for the target pid fd list.
    let needed = unsafe { proc_pidinfo(pid, PROC_PIDLISTFDS, 0, std::ptr::null_mut(), 0) };
    needed < 0
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
fn macos_pid_token_inspect_failed(pid: libc::pid_t) -> bool {
    const KERN_PROCARGS2: libc::c_int = 49;
    if unix_pid_start_tick(pid).is_none() {
        return false;
    }
    let mut mib = [libc::CTL_KERN, KERN_PROCARGS2, pid];
    let mut size = 0usize;
    // SAFETY: size probe for KERN_PROCARGS2.
    let probe = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            mib.len() as u32,
            std::ptr::null_mut(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    probe != 0 || size == 0 || size > 4 * 1024 * 1024
}

#[cfg(all(
    unix,
    not(any(
        target_os = "linux",
        target_os = "android",
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "dragonfly",
        target_os = "openbsd",
        target_os = "netbsd"
    ))
))]
fn unix_pid_holds_notify_pipe(_params: NotifyPipeId) -> bool {
    false
}

#[cfg(unix)]
fn kill_pids_with_spawn_token(token: &str) -> Result<()> {
    let table = unix_process_table()?;
    let self_pid = libc::pid_t::try_from(std::process::id())
        .map_err(|_| Error::Internal("process id does not fit pid_t".into()))?;
    let mut index = 0usize;
    while index < table.len() && index < MAX_DESCENDANT_SCAN {
        let Some(&(pid, _)) = table.get(index) else {
            break;
        };
        index = index.saturating_add(1);
        if pid <= 1 || pid == self_pid {
            continue;
        }
        if !unix_pid_has_spawn_token(pid, token) {
            continue;
        }
        let tick = unix_pid_start_tick_retry(pid);
        kill_if_spawn_token(pid, token);
        reap_if_adopted_child(pid, tick);
    }
    Ok(())
}

/// Kill processes that still hold this spawn's notify pipe after reparenting.
#[cfg(unix)]
fn kill_pids_holding_notify(params: NotifyPipeId) -> Result<()> {
    let table = unix_process_table()?;
    let self_pid = libc::pid_t::try_from(std::process::id())
        .map_err(|_| Error::Internal("process id does not fit pid_t".into()))?;
    let mut index = 0usize;
    while index < table.len() && index < MAX_DESCENDANT_SCAN {
        let Some(&(pid, _)) = table.get(index) else {
            break;
        };
        index = index.saturating_add(1);
        if pid <= 1 || pid == self_pid {
            continue;
        }
        if !unix_pid_holds_notify_pipe(NotifyPipeId {
            pid,
            dev: params.dev,
            ino: params.ino,
        }) {
            continue;
        }
        let tick = unix_pid_start_tick_retry(pid);
        kill_if_notify_holder(NotifyPipeId {
            pid,
            dev: params.dev,
            ino: params.ino,
        });
        reap_if_adopted_child(pid, tick);
    }
    Ok(())
}

#[cfg(unix)]
fn descendant_identity_still_live(tracker: &DescendantTracker) -> bool {
    let recorded = tracker
        .recorded
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone();
    let mut index = 0usize;
    while index < recorded.len() {
        let Some(&(pid, tick)) = recorded.get(index) else {
            break;
        };
        index = index.saturating_add(1);
        if recorded_descendant_still_live(RecordedDescendant {
            pid,
            tick,
            token: &tracker.token,
        }) {
            return true;
        }
    }
    let Ok(table) = unix_process_table() else {
        return true;
    };
    let Ok(self_pid) = libc::pid_t::try_from(std::process::id()) else {
        return true;
    };
    let mut table_index = 0usize;
    while table_index < table.len() && table_index < MAX_DESCENDANT_SCAN {
        let Some(&(pid, ppid)) = table.get(table_index) else {
            break;
        };
        table_index = table_index.saturating_add(1);
        if pid <= 1 || pid == self_pid {
            continue;
        }
        if pid == tracker.worker && tracker.worker_identity_live() {
            continue;
        }
        if unix_pid_has_spawn_token(pid, &tracker.token)
            || unix_pid_holds_notify_pipe(NotifyPipeId {
                pid,
                dev: tracker.notify_dev,
                ino: tracker.notify_ino,
            })
        {
            return true;
        }
        if descendant_marker_uninspectable(IdentityScanPid {
            tracker,
            pid,
            ppid,
            table: table.as_slice(),
        }) {
            return true;
        }
    }
    false
}

#[cfg(unix)]
struct RecordedDescendant<'a> {
    pid: libc::pid_t,
    tick: u64,
    token: &'a str,
}

#[cfg(unix)]
#[derive(Clone, Copy)]
struct IdentityScanPid<'a> {
    tracker: &'a DescendantTracker,
    pid: libc::pid_t,
    ppid: libc::pid_t,
    table: &'a [(libc::pid_t, libc::pid_t)],
}

/// Fail closed only for a live candidate descendant whose token/FD markers
/// cannot be inspected. Unrelated same-user processes stay out of the verdict.
#[cfg(unix)]
fn descendant_marker_uninspectable(scan: IdentityScanPid<'_>) -> bool {
    let recorded = scan
        .tracker
        .recorded
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone();
    descendant_marker_uninspectable_with_recorded(scan, &recorded)
}

#[cfg(unix)]
fn descendant_marker_uninspectable_with_recorded(
    scan: IdentityScanPid<'_>,
    recorded: &[(libc::pid_t, u64)],
) -> bool {
    if !identity_scan_candidate(scan, recorded) {
        return false;
    }
    unix_pid_marker_inspect_failed(scan.pid)
}

#[cfg(unix)]
fn identity_scan_candidate(scan: IdentityScanPid<'_>, recorded: &[(libc::pid_t, u64)]) -> bool {
    if recorded
        .iter()
        .any(|&(pid, tick)| pid == scan.pid && unix_pid_start_tick_retry(pid) == Some(tick))
    {
        return true;
    }
    if scan.ppid == scan.tracker.worker || recorded.iter().any(|&(pid, _)| pid == scan.ppid) {
        return true;
    }
    if table_pid_is_descendant_of(TableAncestry {
        table: scan.table,
        pid: scan.pid,
        root: scan.tracker.worker,
    }) {
        return true;
    }
    reparented_spawn_candidate(scan)
}

#[cfg(unix)]
struct TableAncestry<'a> {
    table: &'a [(libc::pid_t, libc::pid_t)],
    pid: libc::pid_t,
    root: libc::pid_t,
}

#[cfg(unix)]
fn table_pid_is_descendant_of(params: TableAncestry<'_>) -> bool {
    let mut current = params.pid;
    let mut depth = 0usize;
    while depth < 32 {
        depth = depth.saturating_add(1);
        if current == params.root {
            return true;
        }
        let Some(&(_, ppid)) = params.table.iter().find(|(seen, _)| *seen == current) else {
            return false;
        };
        if ppid <= 1 || ppid == current {
            return false;
        }
        current = ppid;
    }
    false
}

#[cfg(unix)]
fn reparented_spawn_candidate(scan: IdentityScanPid<'_>) -> bool {
    if scan.ppid > 1 {
        let Ok(self_pid) = libc::pid_t::try_from(std::process::id()) else {
            return false;
        };
        if scan.ppid != self_pid {
            return false;
        }
    }
    if !unix_pid_same_user(scan.pid) {
        return false;
    }
    match (
        scan.tracker.worker_tick,
        unix_pid_start_tick_retry(scan.pid),
    ) {
        (Some(worker_tick), Some(pid_tick)) => pid_tick >= worker_tick,
        (None, Some(_)) => scan.tracker.worker_identity_live(),
        _ => false,
    }
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn unix_pid_same_user(pid: libc::pid_t) -> bool {
    let Ok(meta) = std::fs::metadata(format!("/proc/{pid}")) else {
        return false;
    };
    let Ok(self_meta) = std::fs::metadata("/proc/self") else {
        return false;
    };
    use std::os::unix::fs::MetadataExt;
    meta.uid() == self_meta.uid()
}

#[cfg(any(
    target_os = "freebsd",
    target_os = "dragonfly",
    target_os = "openbsd",
    target_os = "netbsd"
))]
fn unix_pid_same_user(pid: libc::pid_t) -> bool {
    let Some(uid) = unix_pid_uid(pid) else {
        return false;
    };
    unix_pid_uid_self() == Some(uid)
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
fn unix_pid_same_user(pid: libc::pid_t) -> bool {
    match (unix_pid_uid(pid), unix_pid_uid_self()) {
        (Some(uid), Some(self_uid)) => uid == self_uid,
        _ => false,
    }
}

#[cfg(all(
    unix,
    not(any(
        target_os = "linux",
        target_os = "android",
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "dragonfly",
        target_os = "openbsd",
        target_os = "netbsd"
    ))
))]
fn unix_pid_same_user(pid: libc::pid_t) -> bool {
    unix_pid_start_tick(pid).is_some()
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn unix_pid_marker_inspect_failed(pid: libc::pid_t) -> bool {
    std::fs::read(format!("/proc/{pid}/environ")).is_err()
        || std::fs::read_dir(format!("/proc/{pid}/fd")).is_err()
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
fn unix_pid_marker_inspect_failed(pid: libc::pid_t) -> bool {
    macos_pid_fd_list_failed(pid) || macos_pid_token_inspect_failed(pid)
}

#[cfg(any(
    target_os = "freebsd",
    target_os = "openbsd",
    target_os = "netbsd",
    target_os = "dragonfly"
))]
fn unix_pid_marker_inspect_failed(pid: libc::pid_t) -> bool {
    if !unix_pid_still_listed(pid) {
        return false;
    }
    unix_pid_start_tick(pid).is_none() || std::fs::read_dir(format!("/proc/{pid}/fd")).is_err()
}

#[cfg(all(
    unix,
    not(any(
        target_os = "linux",
        target_os = "android",
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "dragonfly"
    ))
))]
fn unix_pid_marker_inspect_failed(_pid: libc::pid_t) -> bool {
    false
}

#[cfg(unix)]
fn recorded_descendant_still_live(params: RecordedDescendant<'_>) -> bool {
    if params.tick == 0 {
        return unix_pid_has_spawn_token(params.pid, params.token);
    }
    unix_pid_start_tick_retry(params.pid) == Some(params.tick)
}

#[cfg(unix)]
struct NotifyReadParams<'a> {
    reader: std::fs::File,
    tracker: &'a DescendantTracker,
    stop: &'a AtomicBool,
}

#[cfg(unix)]
fn read_descendant_notifications(params: NotifyReadParams<'_>) {
    use std::io::Read;
    use std::os::fd::AsRawFd;

    let NotifyReadParams {
        mut reader,
        tracker,
        stop,
    } = params;
    if set_fd_nonblocking(reader.as_raw_fd()).is_err() {
        tracker.notify_failed.store(true, Ordering::SeqCst);
        return;
    }
    let mut buf = [0u8; 12];
    let mut got = 0usize;
    let mut spins = 0u32;
    let mut stop_deadline = None;
    while spins < u32::MAX {
        spins = spins.saturating_add(1);
        match reader.read(&mut buf[got..]) {
            Ok(0) => break,
            Ok(n) => {
                got = got.saturating_add(n);
                if got == buf.len() {
                    let pid = i32::from_le_bytes([buf[0], buf[1], buf[2], buf[3]]);
                    let tick = u64::from_le_bytes([
                        buf[4], buf[5], buf[6], buf[7], buf[8], buf[9], buf[10], buf[11],
                    ]);
                    tracker.record_pid(RecordedPid { pid, tick });
                    got = 0;
                }
                if stop.load(Ordering::SeqCst) {
                    let limit = stop_deadline
                        .get_or_insert_with(|| Instant::now() + Duration::from_millis(200));
                    if Instant::now() >= *limit {
                        if got != 0 {
                            tracker.notify_failed.store(true, Ordering::SeqCst);
                        }
                        break;
                    }
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                if stop.load(Ordering::SeqCst) {
                    let limit = stop_deadline
                        .get_or_insert_with(|| Instant::now() + Duration::from_millis(200));
                    if Instant::now() >= *limit {
                        if got != 0 {
                            tracker.notify_failed.store(true, Ordering::SeqCst);
                        }
                        break;
                    }
                }
                thread::sleep(Duration::from_millis(1));
            }
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => {
                tracker.notify_failed.store(true, Ordering::SeqCst);
                break;
            }
        }
    }
}

#[cfg(unix)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum WorkerArmState {
    Stopped,
    Exited,
}

#[cfg(unix)]
fn wait_until_worker_stopped(pid: libc::pid_t) -> Result<WorkerArmState> {
    let mut attempts = 0u32;
    while attempts < 500 {
        attempts = attempts.saturating_add(1);
        // SAFETY: zeroed siginfo_t for waitid output.
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        // SAFETY: observe stop or exit without reaping the worker.
        let rc = unsafe {
            libc::waitid(
                libc::P_PID,
                pid as libc::id_t,
                &mut info,
                libc::WNOHANG | libc::WNOWAIT | libc::WSTOPPED | libc::WEXITED,
            )
        };
        if rc == 0 {
            // SAFETY: waitid returned success and wrote `info`.
            let reported = unsafe { info.si_pid() };
            if reported == pid {
                let code = info.si_code;
                if code == libc::CLD_STOPPED || code == libc::CLD_TRAPPED {
                    return Ok(WorkerArmState::Stopped);
                }
                if code == libc::CLD_EXITED || code == libc::CLD_KILLED || code == libc::CLD_DUMPED
                {
                    return Ok(WorkerArmState::Exited);
                }
            }
        }
        thread::sleep(Duration::from_millis(1));
    }
    Err(Error::Internal(
        "worker did not stop for descendant tracking".into(),
    ))
}

#[cfg(unix)]
fn unix_pid_still_listed(pid: libc::pid_t) -> bool {
    let Ok(table) = unix_process_table() else {
        return true;
    };
    table.iter().any(|&(seen, _)| seen == pid)
}

#[cfg(unix)]
fn unix_pid_start_tick_retry(pid: libc::pid_t) -> Option<u64> {
    let mut attempts = 0u32;
    while attempts < 8 {
        attempts = attempts.saturating_add(1);
        if let Some(tick) = unix_pid_start_tick(pid) {
            return Some(tick);
        }
    }
    None
}

#[cfg(unix)]
fn reap_if_adopted_child(pid: libc::pid_t, tick: Option<u64>) {
    if pid <= 1 {
        return;
    }
    let Some(expected) = tick else {
        return;
    };
    if unix_pid_start_tick_retry(pid) != Some(expected) {
        return;
    }
    // SAFETY: WNOHANG reap only if this supervisor adopted the descendant.
    let _ = unsafe { libc::waitpid(pid, std::ptr::null_mut(), libc::WNOHANG) };
}

/// Linux cgroup v2 attach so `posix_spawn`/`exec` descendants stay killable
/// even when they leave the process group and clear the spawn token.
#[cfg(any(target_os = "linux", target_os = "android"))]
fn linux_prepare_worker_cgroup(token: &str) -> Option<PathBuf> {
    let name = format!("lovelacer-{}-{}", std::process::id(), token);
    let mut parents = Vec::new();
    if let Ok(text) = std::fs::read_to_string("/proc/self/cgroup") {
        for line in text.lines() {
            if let Some(rest) = line.strip_prefix("0::") {
                let rel = rest.trim_start_matches('/');
                parents.push(PathBuf::from("/sys/fs/cgroup").join(rel));
                break;
            }
        }
    }
    parents.push(PathBuf::from("/sys/fs/cgroup"));
    let mut index = 0usize;
    while index < parents.len() {
        let Some(parent) = parents.get(index) else {
            break;
        };
        index = index.saturating_add(1);
        let dir = parent.join(&name);
        if std::fs::create_dir(&dir).is_ok() {
            return Some(dir);
        }
    }
    None
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn linux_kill_worker_cgroup(dir: Option<&std::path::Path>) -> Result<()> {
    let Some(dir) = dir else {
        return Err(Error::Internal("linux worker cgroup was not armed".into()));
    };
    if std::fs::write(dir.join("cgroup.kill"), "1").is_err() {
        linux_kill_cgroup_procs(dir)?;
    }
    let remaining = linux_cgroup_pids(dir)?;
    if !remaining.is_empty() {
        linux_kill_cgroup_procs(dir)?;
    }
    let remaining = linux_cgroup_pids(dir)?;
    if !remaining.is_empty() {
        return Err(Error::Internal(
            "linux worker cgroup still has live processes".into(),
        ));
    }
    let _ = std::fs::remove_dir(dir);
    Ok(())
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn linux_cgroup_pids(dir: &std::path::Path) -> Result<Vec<libc::pid_t>> {
    let text = match std::fs::read_to_string(dir.join("cgroup.procs")) {
        Ok(text) => text,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(err) => return Err(Error::Io(err)),
    };
    let mut pids = Vec::new();
    for token in text.split_whitespace() {
        if pids.len() >= MAX_DESCENDANT_SCAN {
            return Err(Error::Internal(
                "linux cgroup process list exceeded scan bound".into(),
            ));
        }
        let pid = token
            .parse::<libc::pid_t>()
            .map_err(|_| Error::Internal("linux cgroup.procs contained a non-pid".into()))?;
        pids.push(pid);
    }
    Ok(pids)
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn linux_kill_cgroup_procs(dir: &std::path::Path) -> Result<()> {
    let pids = linux_cgroup_pids(dir)?;
    let self_pid = libc::pid_t::try_from(std::process::id())
        .map_err(|_| Error::Internal("process id does not fit pid_t".into()))?;
    let mut index = 0usize;
    while index < pids.len() {
        let Some(&pid) = pids.get(index) else {
            break;
        };
        index = index.saturating_add(1);
        if pid <= 1 || pid == self_pid {
            continue;
        }
        let Some(tick) = unix_pid_start_tick_retry(pid) else {
            continue;
        };
        stop_pid(pid);
        let still_member = linux_cgroup_pids(dir)
            .map(|live| live.contains(&pid))
            .unwrap_or(false);
        if !still_member || unix_pid_start_tick_retry(pid) != Some(tick) {
            continue_pid(pid);
            continue;
        }
        kill_recorded_descendant(pid, tick);
        reap_if_adopted_child(pid, Some(tick));
    }
    Ok(())
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
struct AppleForkWatch<'a> {
    worker: libc::pid_t,
    stop: &'a AtomicBool,
    tracker: &'a DescendantTracker,
    armed: &'a AtomicBool,
}

/// Refresh the descendant set as soon as the worker or a tracked child forks.
#[cfg(any(target_os = "macos", target_os = "ios"))]
fn watch_apple_forks(params: AppleForkWatch<'_>) {
    use std::os::fd::{FromRawFd, OwnedFd};

    // SAFETY: kqueue creates a new kernel event queue owned by this thread.
    let raw = unsafe { libc::kqueue() };
    if raw < 0 {
        params.tracker.scan_failed.store(true, Ordering::SeqCst);
        params.armed.store(true, Ordering::SeqCst);
        return;
    }
    // SAFETY: `raw` is a fresh kqueue descriptor.
    let kq = unsafe { OwnedFd::from_raw_fd(raw) };
    // SAFETY: zeroed kevent is a valid empty change record before field init.
    let mut change: libc::kevent = unsafe { std::mem::zeroed() };
    change.ident = params.worker as usize;
    change.filter = libc::EVFILT_PROC;
    change.flags = libc::EV_ADD | libc::EV_ENABLE | libc::EV_CLEAR;
    // NOTE_TRACK is ENOTSUP on modern macOS; arm NOTE_FORK on the worker and
    // refresh/record children from the process table when a fork fires.
    change.fflags = libc::NOTE_FORK | libc::NOTE_EXIT;
    // SAFETY: zeroed kevent is a valid empty event output slot.
    let mut event: libc::kevent = unsafe { std::mem::zeroed() };
    // SAFETY: register the spawn-held worker pid on this kqueue.
    let registered = unsafe {
        libc::kevent(
            kq.as_raw_fd(),
            &change,
            1,
            std::ptr::null_mut(),
            0,
            std::ptr::null(),
        )
    };
    if registered < 0 {
        params.tracker.scan_failed.store(true, Ordering::SeqCst);
        params.armed.store(true, Ordering::SeqCst);
        return;
    }
    params.armed.store(true, Ordering::SeqCst);
    record_apple_children(AppleChildRecord {
        parent: params.worker,
        tracker: params.tracker,
        kq: kq.as_raw_fd(),
    });
    let timeout = libc::timespec {
        tv_sec: 0,
        tv_nsec: 10_000_000,
    };
    let drain = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    let mut spins = 0u32;
    while !params.stop.load(Ordering::SeqCst) && spins < u32::MAX {
        spins = spins.saturating_add(1);
        // SAFETY: wait for one proc event or the short timeout.
        let n =
            unsafe { libc::kevent(kq.as_raw_fd(), std::ptr::null(), 0, &mut event, 1, &timeout) };
        if n > 0 && (event.fflags & libc::NOTE_FORK) != 0 {
            let parent = event.ident as libc::pid_t;
            record_apple_children(AppleChildRecord {
                parent,
                tracker: params.tracker,
                kq: kq.as_raw_fd(),
            });
            params.tracker.refresh();
        }
    }
    let mut drain_spins = 0u32;
    while drain_spins < 64 {
        drain_spins = drain_spins.saturating_add(1);
        // SAFETY: non-blocking drain of fork events queued before stop.
        let n = unsafe { libc::kevent(kq.as_raw_fd(), std::ptr::null(), 0, &mut event, 1, &drain) };
        if n <= 0 {
            break;
        }
        if (event.fflags & libc::NOTE_FORK) != 0 {
            let parent = event.ident as libc::pid_t;
            record_apple_children(AppleChildRecord {
                parent,
                tracker: params.tracker,
                kq: kq.as_raw_fd(),
            });
            params.tracker.refresh();
        }
    }
    if params.tracker.observed_parent_trusted(params.worker) {
        record_apple_children(AppleChildRecord {
            parent: params.worker,
            tracker: params.tracker,
            kq: kq.as_raw_fd(),
        });
    }
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
struct AppleChildRecord<'a> {
    parent: libc::pid_t,
    tracker: &'a DescendantTracker,
    kq: i32,
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
fn record_apple_children(params: AppleChildRecord<'_>) {
    use std::mem::size_of;

    let AppleChildRecord {
        parent,
        tracker,
        kq,
    } = params;
    if !tracker.observed_parent_trusted(parent) {
        return;
    }
    let parent_tick = unix_pid_start_tick_retry(parent);
    // Darwin `proc_listchildpids` returns a pid count, matching
    // `proc_listallpids`. A NULL probe is not a child count, so grow the
    // buffer until the fill result is strictly smaller than capacity.
    let mut capacity = 16usize;
    let mut pids = vec![0; capacity];
    let mut limit = 0usize;
    let mut attempt = 0u32;
    while attempt < 8 {
        attempt = attempt.saturating_add(1);
        if capacity > 4096 {
            tracker.scan_failed.store(true, Ordering::SeqCst);
            return;
        }
        pids.resize(capacity, 0);
        let bytes = i32::try_from(pids.len().saturating_mul(size_of::<libc::pid_t>())).unwrap_or(0);
        // SAFETY: buffer matches the allocated pid vector.
        let n = unsafe { libc::proc_listchildpids(parent, pids.as_mut_ptr().cast(), bytes) };
        if n < 0 {
            tracker.scan_failed.store(true, Ordering::SeqCst);
            return;
        }
        if n == 0 {
            return;
        }
        if unix_pid_start_tick_retry(parent) != parent_tick
            || !tracker.observed_parent_trusted(parent)
        {
            return;
        }
        limit = n as usize;
        if limit < capacity {
            break;
        }
        capacity = capacity.saturating_mul(2);
        if attempt == 8 {
            tracker.scan_failed.store(true, Ordering::SeqCst);
            return;
        }
    }
    let mut index = 0usize;
    while index < limit {
        let Some(&pid) = pids.get(index) else {
            break;
        };
        index = index.saturating_add(1);
        if pid <= 1 {
            continue;
        }
        if let Some(tick) = unix_pid_start_tick_retry(pid) {
            tracker.record_observed_pid(ObservedPid { pid, tick, parent });
        } else if unix_pid_still_listed(pid) {
            tracker.scan_failed.store(true, Ordering::SeqCst);
        }
        // SAFETY: zeroed kevent is a valid empty change record before field init.
        let mut change: libc::kevent = unsafe { std::mem::zeroed() };
        change.ident = pid as usize;
        change.filter = libc::EVFILT_PROC;
        change.flags = libc::EV_ADD | libc::EV_ENABLE | libc::EV_CLEAR;
        change.fflags = libc::NOTE_FORK | libc::NOTE_EXIT;
        // SAFETY: arm fork/exit watch on a just-observed child pid.
        let _ = unsafe { libc::kevent(kq, &change, 1, std::ptr::null_mut(), 0, std::ptr::null()) };
    }
}

#[cfg(unix)]
struct SubreaperGuard {
    held: bool,
}

#[cfg(unix)]
impl Drop for SubreaperGuard {
    fn drop(&mut self) {
        if !self.held {
            return;
        }
        let previous = SUBREAPER_HOLDERS.fetch_sub(1, Ordering::SeqCst);
        if previous == 1 && SUBREAPER_OWNED.swap(false, Ordering::SeqCst) {
            #[cfg(any(target_os = "linux", target_os = "android"))]
            {
                // SAFETY: restore the host subreaper flag after the last unit.
                let _ = unsafe { libc::prctl(libc::PR_SET_CHILD_SUBREAPER, 0, 0, 0, 0) };
            }
            #[cfg(target_os = "freebsd")]
            {
                // SAFETY: release the FreeBSD reaper after the last unit.
                let _ = unsafe {
                    libc::procctl(
                        libc::P_PID,
                        0 as libc::id_t,
                        libc::PROC_REAP_RELEASE,
                        std::ptr::null_mut(),
                    )
                };
            }
        }
    }
}

#[cfg(unix)]
fn enable_child_subreaper() -> SubreaperGuard {
    let previous = SUBREAPER_HOLDERS.fetch_add(1, Ordering::SeqCst);
    if previous > 0 {
        return SubreaperGuard { held: true };
    }
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        let mut current = 0i32;
        // SAFETY: query the host child-subreaper flag before changing it.
        let got = unsafe { libc::prctl(libc::PR_GET_CHILD_SUBREAPER, &mut current, 0, 0, 0) };
        if got == 0 && current != 0 {
            return SubreaperGuard { held: true };
        }
        // SAFETY: best-effort subreaper so orphaned worker descendants
        // reparent here instead of init. Failure leaves process-group,
        // recorded-tick, and token reap in place.
        let set = unsafe { libc::prctl(libc::PR_SET_CHILD_SUBREAPER, 1, 0, 0, 0) };
        if set == 0 {
            SUBREAPER_OWNED.store(true, Ordering::SeqCst);
        }
        SubreaperGuard { held: true }
    }
    #[cfg(target_os = "freebsd")]
    {
        // SAFETY: best-effort FreeBSD reaper acquire for the same reason.
        let set = unsafe {
            libc::procctl(
                libc::P_PID,
                0 as libc::id_t,
                libc::PROC_REAP_ACQUIRE,
                std::ptr::null_mut(),
            )
        };
        if set == 0 {
            SUBREAPER_OWNED.store(true, Ordering::SeqCst);
        }
        SubreaperGuard { held: true }
    }
    #[cfg(not(any(target_os = "linux", target_os = "android", target_os = "freebsd")))]
    {
        SubreaperGuard { held: true }
    }
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn unix_process_table() -> Result<Vec<(libc::pid_t, libc::pid_t)>> {
    unix_process_table_procfs()
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn unix_pid_has_spawn_token(pid: libc::pid_t, token: &str) -> bool {
    unix_procfs_has_spawn_token(pid, token)
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
fn unix_process_table() -> Result<Vec<(libc::pid_t, libc::pid_t)>> {
    use std::mem::size_of;

    // SAFETY: proc_listallpids is the macOS process-list interface.
    unsafe extern "C" {
        fn proc_listallpids(buffer: *mut core::ffi::c_void, buffersize: i32) -> i32;
    }
    // SAFETY: null buffer asks for the current pid count.
    let needed = unsafe { proc_listallpids(std::ptr::null_mut(), 0) };
    if needed < 0 {
        return Err(Error::Io(std::io::Error::last_os_error()));
    }
    if needed == 0 {
        return Err(Error::Internal(
            "process table scan returned no processes".into(),
        ));
    }
    let mut capacity = (needed as usize).saturating_add(32);
    let mut attempt = 0u32;
    while attempt < 4 {
        attempt = attempt.saturating_add(1);
        if capacity > MAX_DESCENDANT_SCAN {
            return Err(Error::Internal(
                "process table exceeded descendant scan bound".into(),
            ));
        }
        let mut pids = vec![0; capacity];
        let bytes = i32::try_from(pids.len().saturating_mul(size_of::<libc::pid_t>()))
            .map_err(|_| Error::Internal("process table byte length overflow".into()))?;
        // SAFETY: buffer length matches the pid vector capacity.
        let count = unsafe { proc_listallpids(pids.as_mut_ptr().cast(), bytes) };
        if count <= 0 {
            return Err(Error::Io(std::io::Error::last_os_error()));
        }
        if (count as usize) < capacity {
            return unix_process_table_from_pids(&pids, count as usize);
        }
        capacity = (count as usize).saturating_add(64);
    }
    Err(Error::Internal(
        "process table grew past the allocated scan buffer".into(),
    ))
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
fn unix_process_table_from_pids(
    pids: &[libc::pid_t],
    limit: usize,
) -> Result<Vec<(libc::pid_t, libc::pid_t)>> {
    let mut table = Vec::new();
    let mut index = 0usize;
    while index < limit {
        let Some(&pid) = pids.get(index) else {
            break;
        };
        index = index.saturating_add(1);
        if pid <= 0 {
            continue;
        }
        // Keep the PID even when ppid cannot be read so token/notify scans
        // still observe it. Ancestry walks treat an unknown parent as unrelated.
        let ppid = unix_pid_ppid(pid).unwrap_or(-1);
        table.push((pid, ppid));
    }
    Ok(table)
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
fn unix_pid_has_spawn_token(pid: libc::pid_t, token: &str) -> bool {
    const KERN_PROCARGS2: libc::c_int = 49;
    let mut mib = [libc::CTL_KERN, KERN_PROCARGS2, pid];
    let mut size = 0usize;
    // SAFETY: size probe for KERN_PROCARGS2.
    let probe = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            mib.len() as u32,
            std::ptr::null_mut(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if probe != 0 || size == 0 || size > 4 * 1024 * 1024 {
        return false;
    }
    let mut buf = vec![0u8; size];
    // SAFETY: sysctl fills the sized PROCARGS2 buffer.
    let rc = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            mib.len() as u32,
            buf.as_mut_ptr().cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc != 0 {
        return false;
    }
    buf.truncate(size);
    environ_bytes_have_token(&buf, token)
}

#[cfg(target_os = "freebsd")]
fn unix_process_table() -> Result<Vec<(libc::pid_t, libc::pid_t)>> {
    const KERN_PROC_PROC: libc::c_int = 8;
    let mut mib = [libc::CTL_KERN, libc::KERN_PROC, KERN_PROC_PROC, 0];
    let mut size = 0usize;
    // SAFETY: size probe for the FreeBSD process table.
    let probe = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            mib.len() as u32,
            std::ptr::null_mut(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if probe != 0 || size == 0 {
        return Err(Error::Io(std::io::Error::last_os_error()));
    }
    let entry = core::mem::size_of::<libc::kinfo_proc>();
    if entry == 0 || size / entry > MAX_DESCENDANT_SCAN {
        return Err(Error::Internal(
            "process table exceeded descendant scan bound".into(),
        ));
    }
    let mut buf = vec![0u8; size];
    // SAFETY: sysctl fills the sized kinfo_proc table.
    let rc = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            mib.len() as u32,
            buf.as_mut_ptr().cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc != 0 {
        return Err(Error::Io(std::io::Error::last_os_error()));
    }
    let mut table = Vec::new();
    let mut offset = 0usize;
    while offset.saturating_add(entry) <= size && table.len() < MAX_DESCENDANT_SCAN {
        // SAFETY: offset stays within the sysctl buffer and kinfo_proc is POD.
        let info = unsafe {
            std::ptr::read_unaligned(buf.as_ptr().add(offset).cast::<libc::kinfo_proc>())
        };
        offset = offset.saturating_add(entry);
        if info.ki_pid > 0 {
            table.push((info.ki_pid, info.ki_ppid));
        }
    }
    Ok(table)
}

#[cfg(target_os = "freebsd")]
fn unix_pid_has_spawn_token(pid: libc::pid_t, token: &str) -> bool {
    const KERN_PROC_ENV: libc::c_int = 35;
    let mut mib = [libc::CTL_KERN, libc::KERN_PROC, KERN_PROC_ENV, pid];
    let mut size = 0usize;
    // SAFETY: size probe for the FreeBSD process environment.
    let probe = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            mib.len() as u32,
            std::ptr::null_mut(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if probe != 0 || size == 0 || size > 4 * 1024 * 1024 {
        return false;
    }
    let mut buf = vec![0u8; size];
    // SAFETY: sysctl fills the sized environment buffer.
    let rc = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            mib.len() as u32,
            buf.as_mut_ptr().cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc != 0 {
        return false;
    }
    buf.truncate(size);
    environ_bytes_have_token(&buf, token)
}

#[cfg(target_os = "openbsd")]
fn unix_process_table() -> Result<Vec<(libc::pid_t, libc::pid_t)>> {
    unix_bsd_kinfo_table(OpenBsdKinfo)
}

#[cfg(target_os = "netbsd")]
fn unix_process_table() -> Result<Vec<(libc::pid_t, libc::pid_t)>> {
    unix_bsd_kinfo_table(NetBsdKinfo)
}

#[cfg(target_os = "dragonfly")]
fn unix_process_table() -> Result<Vec<(libc::pid_t, libc::pid_t)>> {
    let mut mib = [libc::CTL_KERN, libc::KERN_PROC, libc::KERN_PROC_ALL, 0];
    let mut size = 0usize;
    // SAFETY: size probe for the DragonFly process table.
    let probe = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            mib.len() as u32,
            std::ptr::null_mut(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if probe != 0 || size == 0 {
        return Err(Error::Io(std::io::Error::last_os_error()));
    }
    let entry = core::mem::size_of::<libc::kinfo_proc>();
    if entry == 0 || size / entry > MAX_DESCENDANT_SCAN {
        return Err(Error::Internal(
            "process table exceeded descendant scan bound".into(),
        ));
    }
    let mut buf = vec![0u8; size];
    // SAFETY: sysctl fills the sized kinfo_proc table.
    let rc = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            mib.len() as u32,
            buf.as_mut_ptr().cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc != 0 {
        return Err(Error::Io(std::io::Error::last_os_error()));
    }
    let mut table = Vec::new();
    let mut offset = 0usize;
    while offset.saturating_add(entry) <= size && table.len() < MAX_DESCENDANT_SCAN {
        // SAFETY: offset stays within the sysctl buffer and kinfo_proc is POD.
        let info = unsafe {
            std::ptr::read_unaligned(buf.as_ptr().add(offset).cast::<libc::kinfo_proc>())
        };
        offset = offset.saturating_add(entry);
        if info.kp_pid > 0 {
            table.push((info.kp_pid, info.kp_ppid));
        }
    }
    Ok(table)
}

#[cfg(target_os = "openbsd")]
fn unix_pid_has_spawn_token(pid: libc::pid_t, token: &str) -> bool {
    unix_sysctl_bytes_have_token(
        &mut [
            libc::CTL_KERN,
            libc::KERN_PROC_ARGS,
            pid,
            libc::KERN_PROC_ENV,
        ],
        token,
    )
}

#[cfg(target_os = "netbsd")]
fn unix_pid_has_spawn_token(pid: libc::pid_t, token: &str) -> bool {
    unix_sysctl_bytes_have_token(
        &mut [
            libc::CTL_KERN,
            libc::KERN_PROC_ARGS,
            pid,
            libc::KERN_PROC_ENV,
        ],
        token,
    )
}

#[cfg(target_os = "dragonfly")]
fn unix_pid_has_spawn_token(pid: libc::pid_t, token: &str) -> bool {
    // DragonFly has no KERN_PROC_ENV; KERN_PROC_ARGS is argv, not environ.
    let Ok(bytes) = std::fs::read(format!("/proc/{pid}/environ")) else {
        return false;
    };
    let needle = format!("LOVELACER_WORKER_TOKEN={token}");
    bytes
        .split(|b| *b == 0)
        .any(|entry| entry == needle.as_bytes())
}

#[cfg(all(
    unix,
    not(any(
        target_os = "linux",
        target_os = "android",
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "dragonfly"
    ))
))]
fn unix_process_table() -> Result<Vec<(libc::pid_t, libc::pid_t)>> {
    unix_process_table_procfs()
}

#[cfg(all(
    unix,
    not(any(
        target_os = "linux",
        target_os = "android",
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "dragonfly"
    ))
))]
fn unix_pid_has_spawn_token(pid: libc::pid_t, token: &str) -> bool {
    unix_procfs_has_spawn_token(pid, token)
}

#[cfg(all(
    unix,
    not(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "dragonfly"
    ))
))]
fn unix_process_table_procfs() -> Result<Vec<(libc::pid_t, libc::pid_t)>> {
    let entries = std::fs::read_dir("/proc").map_err(Error::Io)?;
    let mut table = Vec::new();
    for entry in entries.flatten() {
        if table.len() >= MAX_DESCENDANT_SCAN {
            return Err(Error::Internal(
                "process table exceeded descendant scan bound".into(),
            ));
        }
        let name = entry.file_name();
        let Some(text) = name.to_str() else {
            continue;
        };
        let Ok(pid) = text.parse::<libc::pid_t>() else {
            continue;
        };
        // Keep the PID even when ppid cannot be read so token/notify scans
        // still observe it. Ancestry walks treat an unknown parent as unrelated.
        let ppid = unix_pid_ppid(pid).unwrap_or(-1);
        table.push((pid, ppid));
    }
    if table.is_empty() {
        return Err(Error::Internal(
            "process table scan returned no processes".into(),
        ));
    }
    Ok(table)
}

#[cfg(all(
    unix,
    not(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "dragonfly"
    ))
))]
fn unix_procfs_has_spawn_token(pid: libc::pid_t, token: &str) -> bool {
    let Ok(bytes) = std::fs::read(format!("/proc/{pid}/environ")) else {
        return false;
    };
    environ_bytes_have_token(&bytes, token)
}

#[cfg(any(target_os = "openbsd", target_os = "netbsd"))]
trait BsdKinfoLayout {
    fn mib(&self) -> [libc::c_int; 6];
    fn entry_size(&self) -> usize;
    fn pid_ppid(&self, entry: &[u8]) -> Option<(libc::pid_t, libc::pid_t)>;
}

#[cfg(target_os = "openbsd")]
struct OpenBsdKinfo;

#[cfg(target_os = "openbsd")]
impl BsdKinfoLayout for OpenBsdKinfo {
    fn mib(&self) -> [libc::c_int; 6] {
        [
            libc::CTL_KERN,
            libc::KERN_PROC,
            libc::KERN_PROC_ALL,
            0,
            core::mem::size_of::<libc::kinfo_proc>() as libc::c_int,
            0,
        ]
    }

    fn entry_size(&self) -> usize {
        core::mem::size_of::<libc::kinfo_proc>()
    }

    fn pid_ppid(&self, entry: &[u8]) -> Option<(libc::pid_t, libc::pid_t)> {
        if entry.len() < self.entry_size() {
            return None;
        }
        // SAFETY: entry is a sized kinfo_proc record from sysctl.
        let info = unsafe { std::ptr::read_unaligned(entry.as_ptr().cast::<libc::kinfo_proc>()) };
        Some((info.p_pid, info.p_ppid))
    }
}

#[cfg(target_os = "netbsd")]
struct NetBsdKinfo;

#[cfg(target_os = "netbsd")]
impl BsdKinfoLayout for NetBsdKinfo {
    fn mib(&self) -> [libc::c_int; 6] {
        [
            libc::CTL_KERN,
            libc::KERN_PROC2,
            libc::KERN_PROC_ALL,
            0,
            core::mem::size_of::<libc::kinfo_proc2>() as libc::c_int,
            0,
        ]
    }

    fn entry_size(&self) -> usize {
        core::mem::size_of::<libc::kinfo_proc2>()
    }

    fn pid_ppid(&self, entry: &[u8]) -> Option<(libc::pid_t, libc::pid_t)> {
        if entry.len() < self.entry_size() {
            return None;
        }
        // SAFETY: entry is a sized kinfo_proc2 record from sysctl.
        let info = unsafe { std::ptr::read_unaligned(entry.as_ptr().cast::<libc::kinfo_proc2>()) };
        Some((info.p_pid, info.p_ppid))
    }
}

#[cfg(any(target_os = "openbsd", target_os = "netbsd"))]
fn unix_bsd_kinfo_table(layout: impl BsdKinfoLayout) -> Result<Vec<(libc::pid_t, libc::pid_t)>> {
    let mut mib = layout.mib();
    let mut size = 0usize;
    // SAFETY: size probe for the BSD process table.
    let probe = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            mib.len() as u32,
            std::ptr::null_mut(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if probe != 0 || size == 0 {
        return Err(Error::Io(std::io::Error::last_os_error()));
    }
    let entry = layout.entry_size();
    if entry == 0 || size / entry > MAX_DESCENDANT_SCAN {
        return Err(Error::Internal(
            "process table exceeded descendant scan bound".into(),
        ));
    }
    let mut buf = vec![0u8; size];
    // SAFETY: sysctl fills the sized process table.
    let rc = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            mib.len() as u32,
            buf.as_mut_ptr().cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc != 0 {
        return Err(Error::Io(std::io::Error::last_os_error()));
    }
    let mut table = Vec::new();
    let mut offset = 0usize;
    while offset.saturating_add(entry) <= size && table.len() < MAX_DESCENDANT_SCAN {
        let Some(slice) = buf.get(offset..offset.saturating_add(entry)) else {
            break;
        };
        offset = offset.saturating_add(entry);
        let Some((pid, ppid)) = layout.pid_ppid(slice) else {
            continue;
        };
        if pid > 0 {
            table.push((pid, ppid));
        }
    }
    Ok(table)
}

#[cfg(any(target_os = "openbsd", target_os = "netbsd", target_os = "dragonfly"))]
fn unix_sysctl_bytes_have_token(mib: &mut [libc::c_int], token: &str) -> bool {
    let mut size = 0usize;
    // SAFETY: size probe for process argv/environ.
    let probe = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            mib.len() as u32,
            std::ptr::null_mut(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if probe != 0 || size == 0 || size > 4 * 1024 * 1024 {
        return false;
    }
    let mut buf = vec![0u8; size];
    // SAFETY: sysctl fills the sized argv/environ buffer.
    let rc = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            mib.len() as u32,
            buf.as_mut_ptr().cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc != 0 {
        return false;
    }
    buf.truncate(size);
    environ_bytes_have_token(&buf, token)
}

#[cfg(unix)]
fn environ_bytes_have_token(bytes: &[u8], token: &str) -> bool {
    let mut needle = String::from(WORKER_SPAWN_TOKEN_ENV);
    needle.push('=');
    needle.push_str(token);
    let needle = needle.as_bytes();
    if needle.is_empty() || bytes.len() < needle.len() {
        return false;
    }
    let mut index = 0usize;
    while index + needle.len() <= bytes.len() {
        let at_boundary = index == 0 || bytes.get(index.saturating_sub(1)) == Some(&0);
        if at_boundary && bytes.get(index..index + needle.len()) == Some(needle) {
            let end = index + needle.len();
            if end == bytes.len() || bytes.get(end) == Some(&0) {
                return true;
            }
        }
        index = index.saturating_add(1);
    }
    false
}

/// Signal the worker process group created at spawn. Caller must ensure `pid`
/// is still pinned (live child or unreaped zombie).
#[cfg(unix)]
fn signal_worker_process_group(pid: libc::pid_t, sig: libc::c_int) {
    if pid <= 0 {
        return;
    }
    // SAFETY: negative pgid is the worker group created at spawn.
    let _ = unsafe { libc::kill(-pid, sig) };
}

/// Signal the unreaped worker PID itself. waitid ownership pins the PID, so a
/// `setsid` leader is still reachable after it leaves the spawn process group.
#[cfg(unix)]
fn signal_unreaped_worker(pid: libc::pid_t, sig: libc::c_int) {
    if pid <= 1 {
        return;
    }
    match unix_waitid_child_state(pid) {
        Ok(UnixChildState::Running) | Ok(UnixChildState::Exited) => {
            // SAFETY: waitid still reports this PID as our child or unreaped zombie.
            let _ = unsafe { libc::kill(pid, sig) };
        }
        _ => {}
    }
}

/// Child liveness without reaping (`WNOWAIT`), so hang-kill can still signal
/// the spawn-time process group after the leader exits.
#[cfg(unix)]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum UnixChildState {
    Running,
    Exited,
    NotOurs,
}

#[cfg(unix)]
fn unix_waitid_child_state(pid: libc::pid_t) -> Result<UnixChildState> {
    if pid <= 0 {
        return Ok(UnixChildState::NotOurs);
    }
    let mut attempts = 0u32;
    while attempts < 8 {
        attempts = attempts.saturating_add(1);
        // SAFETY: zeroed siginfo_t for waitid output.
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        // SAFETY: waitid on a candidate child with WNOWAIT (no reap) + WNOHANG.
        let rc = unsafe {
            libc::waitid(
                libc::P_PID,
                pid as libc::id_t,
                &mut info,
                libc::WNOHANG | libc::WNOWAIT | libc::WEXITED,
            )
        };
        if rc == 0 {
            // SAFETY: waitid returned success and wrote `info`.
            let reported = unsafe { info.si_pid() };
            if reported == 0 {
                return Ok(UnixChildState::Running);
            }
            if reported == pid {
                return Ok(UnixChildState::Exited);
            }
            return Ok(UnixChildState::NotOurs);
        }
        let err = std::io::Error::last_os_error();
        if err.raw_os_error() == Some(libc::EINTR) {
            continue;
        }
        if err.raw_os_error() == Some(libc::ECHILD) {
            return Ok(UnixChildState::NotOurs);
        }
        return Err(Error::Io(err));
    }
    Err(Error::Io(std::io::Error::other(
        "waitid interrupted while checking worker state",
    )))
}

/// Kernel start identity for `pid` (PID-reuse defense alongside ppid/waitid).
///
/// - Linux: `/proc/<pid>/stat` field 22 (starttime)
/// - macOS: `proc_bsdinfo` `pbi_start_tvsec`/`pbi_start_tvusec`
/// - FreeBSD: `kinfo_proc.ki_start`
#[cfg(unix)]
fn unix_pid_start_tick(pid: libc::pid_t) -> Option<u64> {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        unix_procfs_start_tick(pid)
    }
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    {
        // `pbi_start_tvsec` / `pbi_start_tvusec` sit at offsets 120 / 128 in
        // `proc_bsdinfo` (see sys/proc_info.h); pack into one u64 identity.
        const PROC_PIDTBSDINFO: i32 = 3;
        const START_SEC_OFFSET: usize = 120;
        const START_USEC_OFFSET: usize = 128;
        // SAFETY: proc_pidinfo is the macOS process-info interface.
        unsafe extern "C" {
            fn proc_pidinfo(
                pid: i32,
                flavor: i32,
                arg: u64,
                buffer: *mut core::ffi::c_void,
                buffersize: i32,
            ) -> i32;
        }
        let mut buf = [0u8; 512];
        // SAFETY: writes into a stack buffer whose size is passed explicitly.
        let n = unsafe {
            proc_pidinfo(
                pid,
                PROC_PIDTBSDINFO,
                0,
                buf.as_mut_ptr().cast(),
                buf.len() as i32,
            )
        };
        if n < (START_USEC_OFFSET + 8) as i32 {
            return None;
        }
        let sec = u64::from_ne_bytes(
            buf[START_SEC_OFFSET..START_SEC_OFFSET + 8]
                .try_into()
                .ok()?,
        );
        let usec = u64::from_ne_bytes(
            buf[START_USEC_OFFSET..START_USEC_OFFSET + 8]
                .try_into()
                .ok()?,
        );
        Some(
            sec.saturating_mul(1_000_000)
                .saturating_add(usec.min(999_999)),
        )
    }
    #[cfg(target_os = "freebsd")]
    {
        let mut mib = [libc::CTL_KERN, libc::KERN_PROC, libc::KERN_PROC_PID, pid];
        // SAFETY: zeroed kinfo_proc for sysctl output.
        let mut info: libc::kinfo_proc = unsafe { std::mem::zeroed() };
        let mut size = core::mem::size_of_val(&info);
        // SAFETY: sysctl KERN_PROC_PID fills kinfo_proc for this pid.
        let rc = unsafe {
            libc::sysctl(
                mib.as_mut_ptr(),
                mib.len() as u32,
                (&raw mut info).cast(),
                &mut size,
                std::ptr::null_mut(),
                0,
            )
        };
        if rc != 0 {
            return None;
        }
        let sec = info.ki_start.tv_sec as u64;
        let usec = info.ki_start.tv_usec as u64;
        Some(
            sec.saturating_mul(1_000_000)
                .saturating_add(usec.min(999_999)),
        )
    }
    #[cfg(target_os = "openbsd")]
    {
        unix_openbsd_start_tick(pid)
    }
    #[cfg(target_os = "netbsd")]
    {
        unix_netbsd_start_tick(pid)
    }
    #[cfg(target_os = "dragonfly")]
    {
        unix_dragonfly_start_tick(pid)
    }
    #[cfg(all(
        unix,
        not(any(
            target_os = "linux",
            target_os = "android",
            target_os = "macos",
            target_os = "ios",
            target_os = "freebsd",
            target_os = "openbsd",
            target_os = "netbsd",
            target_os = "dragonfly"
        ))
    ))]
    {
        unix_procfs_start_tick(pid)
    }
}

/// Portable child-ownership probe that does not reap (keeps `Child::wait` valid).
#[cfg(unix)]
fn unix_waitid_owns_child(pid: libc::pid_t) -> bool {
    // SAFETY: zeroed siginfo_t for waitid output.
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    // SAFETY: waitid on a candidate child with WNOWAIT (no reap) + WNOHANG.
    let rc = unsafe {
        libc::waitid(
            libc::P_PID,
            pid as libc::id_t,
            &mut info,
            libc::WNOHANG | libc::WNOWAIT | libc::WEXITED,
        )
    };
    if rc == 0 {
        return true;
    }
    // ECHILD => not our child. EINVAL (no WNOWAIT) => fail closed.
    false
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn unix_pid_ppid(pid: libc::pid_t) -> Option<libc::pid_t> {
    unix_procfs_ppid(pid)
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
fn unix_pid_ppid(pid: libc::pid_t) -> Option<libc::pid_t> {
    // `proc_bsdinfo.pbi_ppid` is the 5th u32 (offset 16) in PROC_PIDTBSDINFO.
    const PROC_PIDTBSDINFO: i32 = 3;
    const PPID_OFFSET: usize = 16;
    // SAFETY: proc_pidinfo is the macOS process-info interface.
    unsafe extern "C" {
        fn proc_pidinfo(
            pid: i32,
            flavor: i32,
            arg: u64,
            buffer: *mut core::ffi::c_void,
            buffersize: i32,
        ) -> i32;
    }
    let mut buf = [0u8; 512];
    // SAFETY: writes into a stack buffer whose size is passed explicitly.
    let n = unsafe {
        proc_pidinfo(
            pid,
            PROC_PIDTBSDINFO,
            0,
            buf.as_mut_ptr().cast(),
            buf.len() as i32,
        )
    };
    if n < (PPID_OFFSET + 4) as i32 {
        return None;
    }
    let ppid = u32::from_ne_bytes(buf[PPID_OFFSET..PPID_OFFSET + 4].try_into().ok()?);
    Some(ppid as libc::pid_t)
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
fn unix_pid_uid(pid: libc::pid_t) -> Option<u32> {
    // `proc_bsdinfo.pbi_uid` sits at offset 20 in PROC_PIDTBSDINFO.
    const PROC_PIDTBSDINFO: i32 = 3;
    const UID_OFFSET: usize = 20;
    // SAFETY: proc_pidinfo is the macOS process-info interface.
    unsafe extern "C" {
        fn proc_pidinfo(
            pid: i32,
            flavor: i32,
            arg: u64,
            buffer: *mut core::ffi::c_void,
            buffersize: i32,
        ) -> i32;
    }
    let mut buf = [0u8; 512];
    // SAFETY: writes into a stack buffer whose size is passed explicitly.
    let n = unsafe {
        proc_pidinfo(
            pid,
            PROC_PIDTBSDINFO,
            0,
            buf.as_mut_ptr().cast(),
            buf.len() as i32,
        )
    };
    if n < (UID_OFFSET + 4) as i32 {
        return None;
    }
    let uid = u32::from_ne_bytes(buf[UID_OFFSET..UID_OFFSET + 4].try_into().ok()?);
    Some(uid)
}

#[cfg(any(target_os = "macos", target_os = "ios"))]
fn unix_pid_uid_self() -> Option<u32> {
    let pid = libc::pid_t::try_from(std::process::id()).ok()?;
    unix_pid_uid(pid)
}

#[cfg(target_os = "freebsd")]
fn unix_pid_uid(pid: libc::pid_t) -> Option<u32> {
    let mut mib = [libc::CTL_KERN, libc::KERN_PROC, libc::KERN_PROC_PID, pid];
    // SAFETY: zeroed kinfo_proc for sysctl output.
    let mut info: libc::kinfo_proc = unsafe { std::mem::zeroed() };
    let mut size = core::mem::size_of_val(&info);
    // SAFETY: sysctl KERN_PROC_PID fills kinfo_proc for this pid.
    let rc = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            mib.len() as u32,
            (&raw mut info).cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc != 0 {
        return None;
    }
    Some(info.ki_uid)
}

#[cfg(target_os = "freebsd")]
fn unix_pid_uid_self() -> Option<u32> {
    let pid = libc::pid_t::try_from(std::process::id()).ok()?;
    unix_pid_uid(pid)
}

#[cfg(target_os = "openbsd")]
fn unix_pid_uid(pid: libc::pid_t) -> Option<u32> {
    unix_openbsd_kinfo(pid).map(|info| info.p_uid)
}

#[cfg(target_os = "openbsd")]
fn unix_pid_uid_self() -> Option<u32> {
    let pid = libc::pid_t::try_from(std::process::id()).ok()?;
    unix_pid_uid(pid)
}

#[cfg(target_os = "netbsd")]
fn unix_pid_uid(pid: libc::pid_t) -> Option<u32> {
    unix_netbsd_kinfo(pid).map(|info| info.p_uid)
}

#[cfg(target_os = "netbsd")]
fn unix_pid_uid_self() -> Option<u32> {
    let pid = libc::pid_t::try_from(std::process::id()).ok()?;
    unix_pid_uid(pid)
}

#[cfg(target_os = "dragonfly")]
fn unix_pid_uid(pid: libc::pid_t) -> Option<u32> {
    unix_dragonfly_kinfo(pid).map(|info| info.kp_uid)
}

#[cfg(target_os = "dragonfly")]
fn unix_pid_uid_self() -> Option<u32> {
    let pid = libc::pid_t::try_from(std::process::id()).ok()?;
    unix_pid_uid(pid)
}

#[cfg(target_os = "freebsd")]
fn unix_pid_ppid(pid: libc::pid_t) -> Option<libc::pid_t> {
    let mut mib = [libc::CTL_KERN, libc::KERN_PROC, libc::KERN_PROC_PID, pid];
    // SAFETY: zeroed kinfo_proc for sysctl output.
    let mut info: libc::kinfo_proc = unsafe { std::mem::zeroed() };
    let mut size = core::mem::size_of_val(&info);
    // SAFETY: sysctl KERN_PROC_PID fills kinfo_proc for this pid.
    let rc = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            mib.len() as u32,
            (&raw mut info).cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc != 0 {
        return None;
    }
    Some(info.ki_ppid)
}

#[cfg(target_os = "openbsd")]
fn unix_pid_ppid(pid: libc::pid_t) -> Option<libc::pid_t> {
    unix_openbsd_kinfo(pid).map(|info| info.p_ppid)
}

#[cfg(target_os = "netbsd")]
fn unix_pid_ppid(pid: libc::pid_t) -> Option<libc::pid_t> {
    unix_netbsd_kinfo(pid).map(|info| info.p_ppid)
}

#[cfg(target_os = "dragonfly")]
fn unix_pid_ppid(pid: libc::pid_t) -> Option<libc::pid_t> {
    unix_dragonfly_kinfo(pid).map(|info| info.kp_ppid)
}

#[cfg(all(
    unix,
    not(any(
        target_os = "linux",
        target_os = "android",
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "dragonfly"
    ))
))]
fn unix_pid_ppid(pid: libc::pid_t) -> Option<libc::pid_t> {
    unix_procfs_ppid(pid)
}

#[cfg(all(
    unix,
    not(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "dragonfly"
    ))
))]
fn unix_procfs_ppid(pid: libc::pid_t) -> Option<libc::pid_t> {
    let text = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let close = text.rfind(')')?;
    let rest = text.get(close.saturating_add(2)..)?;
    let mut fields = rest.split_whitespace();
    let _state = fields.next()?;
    let ppid = fields.next()?.parse::<libc::pid_t>().ok()?;
    Some(ppid)
}

#[cfg(all(
    unix,
    not(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd",
        target_os = "dragonfly"
    ))
))]
fn unix_procfs_start_tick(pid: libc::pid_t) -> Option<u64> {
    let text = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let close = text.rfind(')')?;
    let rest = text.get(close.saturating_add(2)..)?;
    let mut fields = rest.split_whitespace();
    // After `)`: state(1) … starttime is overall field 22 → index 19 here.
    let mut index = 0usize;
    while index < 19 {
        let _ = fields.next()?;
        index = index.saturating_add(1);
    }
    fields.next()?.parse::<u64>().ok()
}

#[cfg(target_os = "openbsd")]
fn unix_openbsd_kinfo(pid: libc::pid_t) -> Option<libc::kinfo_proc> {
    let mut mib = [
        libc::CTL_KERN,
        libc::KERN_PROC,
        libc::KERN_PROC_PID,
        pid,
        core::mem::size_of::<libc::kinfo_proc>() as libc::c_int,
        1,
    ];
    // SAFETY: zeroed kinfo_proc for sysctl output.
    let mut info: libc::kinfo_proc = unsafe { std::mem::zeroed() };
    let mut size = core::mem::size_of_val(&info);
    // SAFETY: sysctl KERN_PROC_PID fills kinfo_proc for this pid.
    let rc = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            mib.len() as u32,
            (&raw mut info).cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc != 0 {
        return None;
    }
    Some(info)
}

#[cfg(target_os = "openbsd")]
fn unix_openbsd_start_tick(pid: libc::pid_t) -> Option<u64> {
    let info = unix_openbsd_kinfo(pid)?;
    Some(
        info.p_ustart_sec
            .saturating_mul(1_000_000)
            .saturating_add(u64::from(info.p_ustart_usec).min(999_999)),
    )
}

#[cfg(target_os = "netbsd")]
fn unix_netbsd_kinfo(pid: libc::pid_t) -> Option<libc::kinfo_proc2> {
    let mut mib = [
        libc::CTL_KERN,
        libc::KERN_PROC2,
        libc::KERN_PROC_PID,
        pid,
        core::mem::size_of::<libc::kinfo_proc2>() as libc::c_int,
        1,
    ];
    // SAFETY: zeroed kinfo_proc2 for sysctl output.
    let mut info: libc::kinfo_proc2 = unsafe { std::mem::zeroed() };
    let mut size = core::mem::size_of_val(&info);
    // SAFETY: sysctl KERN_PROC_PID fills kinfo_proc2 for this pid.
    let rc = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            mib.len() as u32,
            (&raw mut info).cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc != 0 {
        return None;
    }
    Some(info)
}

#[cfg(target_os = "netbsd")]
fn unix_netbsd_start_tick(pid: libc::pid_t) -> Option<u64> {
    let info = unix_netbsd_kinfo(pid)?;
    Some(
        u64::from(info.p_ustart_sec)
            .saturating_mul(1_000_000)
            .saturating_add(u64::from(info.p_ustart_usec).min(999_999)),
    )
}

#[cfg(target_os = "dragonfly")]
fn unix_dragonfly_kinfo(pid: libc::pid_t) -> Option<libc::kinfo_proc> {
    let mut mib = [libc::CTL_KERN, libc::KERN_PROC, libc::KERN_PROC_PID, pid];
    // SAFETY: zeroed kinfo_proc for sysctl output.
    let mut info: libc::kinfo_proc = unsafe { std::mem::zeroed() };
    let mut size = core::mem::size_of_val(&info);
    // SAFETY: sysctl KERN_PROC_PID fills kinfo_proc for this pid.
    let rc = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            mib.len() as u32,
            (&raw mut info).cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    if rc != 0 {
        return None;
    }
    Some(info)
}

#[cfg(target_os = "dragonfly")]
fn unix_dragonfly_start_tick(pid: libc::pid_t) -> Option<u64> {
    let info = unix_dragonfly_kinfo(pid)?;
    let sec = info.kp_start.tv_sec as u64;
    let usec = info.kp_start.tv_usec as u64;
    Some(
        sec.saturating_mul(1_000_000)
            .saturating_add(usec.min(999_999)),
    )
}

/// FDs the worker child must keep across `pre_exec` surplus-FD scrubbing.
#[cfg(unix)]
#[derive(Clone, Copy)]
struct KeepWorkerFds {
    auth: i32,
    ipc: i32,
    notify: i32,
}

/// In the worker child: clear CLOEXEC on auth/IPC, then close surplus FDs.
#[cfg(unix)]
fn prepare_worker_fds(keep: KeepWorkerFds) -> std::io::Result<()> {
    clear_cloexec_io(keep.auth)?;
    clear_cloexec_io(keep.ipc)?;
    clear_cloexec_io(keep.notify)?;
    // Bound the surplus-FD scrub so pre_exec stays finite without sysconf.
    const FD_SCRUB_LIMIT: i32 = 65_536;
    let mut fd = 3i32;
    while fd < FD_SCRUB_LIMIT {
        if fd != keep.auth && fd != keep.ipc && fd != keep.notify {
            // Keep CLOEXEC descriptors, including the Rust exec-error pipe.
            // SAFETY: fcntl F_GETFD on a candidate surplus FD in the child.
            let flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
            if flags >= 0 && (flags & libc::FD_CLOEXEC) == 0 {
                // SAFETY: close an inheritable surplus FD in the child.
                let _ = unsafe { libc::close(fd) };
            }
        }
        fd = fd.saturating_add(1);
    }
    Ok(())
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn linux_attach_self_to_cgroup(path: &CStr) -> std::io::Result<()> {
    // Async-signal-safe attach: no heap allocation after fork.
    // SAFETY: open the precomputed cgroup.procs path in the child.
    let fd = unsafe { libc::open(path.as_ptr(), libc::O_WRONLY | libc::O_CLOEXEC) };
    if fd < 0 {
        return Err(std::io::Error::last_os_error());
    }
    let mut buf = [0u8; 16];
    let len = write_pid_decimal(std::process::id(), &mut buf);
    // SAFETY: write the decimal pid into cgroup.procs.
    let wrote = unsafe { libc::write(fd, buf.as_ptr().cast(), len) };
    // SAFETY: close the cgroup.procs fd opened above.
    let _ = unsafe { libc::close(fd) };
    if wrote < 0 || wrote as usize != len {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(any(target_os = "linux", target_os = "android"))]
fn write_pid_decimal(mut pid: u32, buf: &mut [u8; 16]) -> usize {
    if pid == 0 {
        buf[0] = b'0';
        return 1;
    }
    let mut tmp = [0u8; 16];
    let mut n = 0usize;
    while pid > 0 && n < tmp.len() {
        tmp[n] = b'0' + (pid % 10) as u8;
        pid /= 10;
        n = n.saturating_add(1);
    }
    let mut index = 0usize;
    while index < n {
        buf[index] = tmp[n.saturating_sub(1).saturating_sub(index)];
        index = index.saturating_add(1);
    }
    n
}

#[cfg(unix)]
fn stop_pid(pid: libc::pid_t) {
    // SAFETY: freeze the candidate so identity cannot change under the kill.
    let _ = unsafe { libc::kill(pid, libc::SIGSTOP) };
}

#[cfg(unix)]
fn continue_pid(pid: libc::pid_t) {
    // SAFETY: resume a process that failed the post-stop identity check.
    let _ = unsafe { libc::kill(pid, libc::SIGCONT) };
}

#[cfg(unix)]
fn kill_stopped_pid(pid: libc::pid_t) {
    // SAFETY: identity was rechecked while the process was stopped.
    let _ = unsafe { libc::kill(pid, libc::SIGKILL) };
}

#[cfg(unix)]
fn kill_if_spawn_token(pid: libc::pid_t, token: &str) {
    stop_pid(pid);
    if !unix_pid_has_spawn_token(pid, token) {
        continue_pid(pid);
        return;
    }
    kill_stopped_pid(pid);
}

#[cfg(unix)]
fn kill_if_notify_holder(params: NotifyPipeId) {
    stop_pid(params.pid);
    if !unix_pid_holds_notify_pipe(params) {
        continue_pid(params.pid);
        return;
    }
    kill_stopped_pid(params.pid);
}

#[cfg(unix)]
fn kill_recorded_descendant(pid: libc::pid_t, tick: u64) {
    if tick == 0 {
        return;
    }
    #[cfg(any(target_os = "linux", target_os = "android"))]
    if let Some(pidfd) = open_linux_pidfd(pid as u32) {
        if unix_pid_start_tick_retry(pid) == Some(tick) {
            // SAFETY: pidfd pins this process across the kill.
            let _ = unsafe {
                libc::syscall(
                    libc::SYS_pidfd_send_signal,
                    pidfd.as_raw_fd(),
                    libc::SIGKILL,
                    std::ptr::null_mut::<libc::c_void>(),
                    0_i32,
                )
            };
        }
        return;
    }
    stop_pid(pid);
    if unix_pid_start_tick_retry(pid) != Some(tick) {
        continue_pid(pid);
        return;
    }
    kill_stopped_pid(pid);
}

#[cfg(unix)]
fn clear_cloexec_io(fd: i32) -> std::io::Result<()> {
    // SAFETY: fcntl F_GETFD on a pipe FD in the worker child.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
    if flags < 0 {
        return Err(std::io::Error::last_os_error());
    }
    // SAFETY: fcntl F_SETFD clearing FD_CLOEXEC so the FD survives exec.
    let rc = unsafe { libc::fcntl(fd, libc::F_SETFD, flags & !libc::FD_CLOEXEC) };
    if rc != 0 {
        return Err(std::io::Error::last_os_error());
    }
    Ok(())
}

/// Open a Linux pidfd for `pid` immediately after spawn. Returns `None` when
/// the kernel lacks pidfd support.
#[cfg(any(target_os = "linux", target_os = "android"))]
fn open_linux_pidfd(pid: u32) -> Option<OwnedFd> {
    let pid = pid as libc::pid_t;
    // SAFETY: pidfd_open on the child we just spawned.
    let pidfd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0_i32) };
    if pidfd < 0 {
        return None;
    }
    // SAFETY: syscall returned a fresh FD owned by this process.
    Some(unsafe { OwnedFd::from_raw_fd(pidfd as i32) })
}

/// Parameters for Linux pidfd hang-kill.
#[cfg(any(target_os = "linux", target_os = "android"))]
struct LinuxPidfdKill<'a> {
    child: &'a mut Child,
    kill_grace: Duration,
    pidfd: &'a OwnedFd,
    tracker: &'a DescendantTracker,
}

/// Linux pidfd-based terminate using an FD opened at spawn.
///
/// Also signals the worker process group so descendants spawned by the unit
/// do not survive hang-kill (parity with the non-pidfd Unix path).
#[cfg(any(target_os = "linux", target_os = "android"))]
fn terminate_linux_pidfd(params: LinuxPidfdKill<'_>) -> Result<bool> {
    let fd = params.pidfd.as_raw_fd();
    let pid = params.child.id() as libc::pid_t;
    if linux_pidfd_exited(fd)? {
        // pidfd readable means the leader exited and is still unreaped, so the
        // PID/pgid cannot have been recycled.
        pin_unix_worker_for_reap(params.tracker, pid);
        let _ = params.child.wait();
        params.tracker.reap_descendants();
        return Ok(true);
    }
    // SAFETY: pidfd_send_signal to the spawn-held pidfd for this child.
    let _ = unsafe {
        libc::syscall(
            libc::SYS_pidfd_send_signal,
            fd,
            libc::SIGTERM,
            std::ptr::null_mut::<libc::c_void>(),
            0_i32,
        )
    };
    // pidfd still refers to this spawn; a missing start tick must not skip
    // the process-group SIGTERM.
    signal_worker_process_group(pid, libc::SIGTERM);
    let grace_deadline = Instant::now() + params.kill_grace;
    let max_grace = poll_iter_bound(params.kill_grace);
    let mut grace_iters = 0u32;
    while grace_iters < max_grace {
        grace_iters = grace_iters.saturating_add(1);
        params.tracker.refresh();
        if linux_pidfd_exited(fd)? {
            pin_unix_worker_for_reap(params.tracker, pid);
            let _ = params.child.wait();
            params.tracker.reap_descendants();
            return Ok(true);
        }
        if Instant::now() >= grace_deadline {
            break;
        }
        thread::sleep(HANG_POLL_SLICE);
    }
    // SAFETY: escalate via the same spawn-held pidfd (no PID reuse).
    let _ = unsafe {
        libc::syscall(
            libc::SYS_pidfd_send_signal,
            fd,
            libc::SIGKILL,
            std::ptr::null_mut::<libc::c_void>(),
            0_i32,
        )
    };
    // Leader is still unreaped (pidfd wait has not been performed), so the
    // spawn-time pgid remains pinned.
    pin_unix_worker_for_reap(params.tracker, pid);
    let _ = params.child.wait();
    params.tracker.reap_descendants();
    Ok(true)
}

/// True when the spawn-held pidfd reports the worker leader has exited.
#[cfg(any(target_os = "linux", target_os = "android"))]
fn linux_pidfd_exited(fd: i32) -> Result<bool> {
    let mut pfd = libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: zero-timeout poll on the spawn-held pidfd.
    let rc = unsafe { libc::poll(&mut pfd, 1, 0) };
    if rc < 0 {
        let err = std::io::Error::last_os_error();
        if err.raw_os_error() == Some(libc::EINTR) {
            return Ok(false);
        }
        return Err(Error::Io(err));
    }
    Ok(rc > 0 && (pfd.revents & (libc::POLLIN | libc::POLLHUP | libc::POLLERR)) != 0)
}

#[cfg(unix)]
fn unix_pipe() -> Result<(OwnedFd, OwnedFd)> {
    let mut fds = [0i32; 2];
    // pipe2(O_CLOEXEC) keeps inherit atomic, preserves PIPE_BUF notify records,
    // and gives both ends the same inode for descendant identity checks.
    #[cfg(any(
        target_os = "linux",
        target_os = "android",
        target_os = "freebsd",
        target_os = "dragonfly",
        target_os = "openbsd",
        target_os = "netbsd"
    ))]
    {
        // SAFETY: pipe2 writes two FDs; O_CLOEXEC is a valid flag.
        let rc = unsafe { libc::pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) };
        if rc != 0 {
            return Err(Error::Io(std::io::Error::last_os_error()));
        }
    }
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    {
        // SAFETY: Darwin pipe2(2) matches Linux semantics with O_CLOEXEC.
        unsafe extern "C" {
            fn pipe2(fds: *mut libc::c_int, flags: libc::c_int) -> libc::c_int;
        }
        // SAFETY: pipe2 writes two FDs; O_CLOEXEC is a valid Darwin flag.
        let rc = unsafe { pipe2(fds.as_mut_ptr(), libc::O_CLOEXEC) };
        if rc != 0 {
            return Err(Error::Io(std::io::Error::last_os_error()));
        }
    }
    #[cfg(all(
        unix,
        not(any(
            target_os = "linux",
            target_os = "android",
            target_os = "freebsd",
            target_os = "dragonfly",
            target_os = "openbsd",
            target_os = "netbsd",
            target_os = "macos",
            target_os = "ios"
        ))
    ))]
    {
        // Last-resort hosts without pipe2: socketpair with SOCK_CLOEXEC when
        // available yields atomic CLOEXEC ends (auth accepts S_IFSOCK too).
        // SAFETY: socketpair writes two FDs; type flags are platform-defined.
        let sock_cloexec = 0x1000_0000i32; // common SOCK_CLOEXEC bit
        let rc = unsafe {
            libc::socketpair(
                libc::AF_UNIX,
                libc::SOCK_STREAM | sock_cloexec,
                0,
                fds.as_mut_ptr(),
            )
        };
        if rc != 0 {
            return Err(Error::Io(std::io::Error::last_os_error()));
        }
    }
    // SAFETY: `fds[0]` was just opened as the read end.
    let reader = unsafe { OwnedFd::from_raw_fd(fds[0]) };
    // SAFETY: `fds[1]` was just opened as the write end.
    let writer = unsafe { OwnedFd::from_raw_fd(fds[1]) };
    Ok((reader, writer))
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

/// After the worker is reaped, bound IPC drain so a `setsid` descendant that
/// still holds the write end cannot stall the supervisor forever.
#[cfg(unix)]
fn ipc_drain_budget(hang_timeout: Duration) -> Duration {
    if hang_timeout.is_zero() {
        Duration::from_secs(2)
    } else {
        hang_timeout.max(Duration::from_millis(200))
    }
}

#[cfg(unix)]
struct IpcDrainParams<'a> {
    reader: std::fs::File,
    wait_done: &'a AtomicBool,
    drain_budget: Duration,
}

#[cfg(unix)]
struct IpcDrainState<'a> {
    wait_done: &'a AtomicBool,
    drain_budget: Duration,
    deadline: Option<Instant>,
}

#[cfg(unix)]
fn read_length_prefixed_until(params: IpcDrainParams<'_>) -> Result<Option<String>> {
    use std::os::fd::AsRawFd;

    let IpcDrainParams {
        mut reader,
        wait_done,
        drain_budget,
    } = params;
    set_fd_nonblocking(reader.as_raw_fd())?;
    let mut state = IpcDrainState {
        wait_done,
        drain_budget,
        deadline: None,
    };
    let mut len_buf = [0u8; 4];
    if !read_exact_ipc(IpcReadExactParams {
        reader: &mut reader,
        buf: &mut len_buf,
        state: &mut state,
    })? {
        return Ok(None);
    }
    let len = u32::from_le_bytes(len_buf) as usize;
    if len > MAX_IPC_FAULT_BYTES {
        return Err(Error::InvalidArgument(format!(
            "IPC fault message too large: {len} bytes"
        )));
    }
    let mut buf = vec![0u8; len];
    if !read_exact_ipc(IpcReadExactParams {
        reader: &mut reader,
        buf: &mut buf,
        state: &mut state,
    })? {
        return Ok(None);
    }
    Ok(Some(String::from_utf8_lossy(&buf).into_owned()))
}

#[cfg(unix)]
fn set_fd_nonblocking(fd: i32) -> Result<()> {
    // SAFETY: fcntl F_GETFL on the supervisor IPC read end.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags < 0 {
        return Err(Error::Io(std::io::Error::last_os_error()));
    }
    // SAFETY: O_NONBLOCK so drain can honor the post-wait deadline.
    let rc = unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) };
    if rc != 0 {
        return Err(Error::Io(std::io::Error::last_os_error()));
    }
    Ok(())
}

#[cfg(unix)]
struct IpcReadExactParams<'a, 'wait> {
    reader: &'a mut std::fs::File,
    buf: &'a mut [u8],
    state: &'a mut IpcDrainState<'wait>,
}

/// Read exactly `buf.len()` bytes. Returns `Ok(false)` on EOF or drain timeout.
#[cfg(unix)]
fn read_exact_ipc(params: IpcReadExactParams<'_, '_>) -> Result<bool> {
    use std::os::fd::AsRawFd;

    let IpcReadExactParams { reader, buf, state } = params;

    let mut got = 0usize;
    let mut spins = 0u32;
    while got < buf.len() && spins < u32::MAX {
        spins = spins.saturating_add(1);
        if state.wait_done.load(Ordering::SeqCst) {
            let limit = state
                .deadline
                .get_or_insert_with(|| Instant::now() + state.drain_budget);
            if Instant::now() >= *limit {
                return Ok(false);
            }
        }
        match reader.read(&mut buf[got..]) {
            Ok(0) => return Ok(false),
            Ok(n) => got = got.saturating_add(n),
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                wait_ipc_readable(reader.as_raw_fd())?;
            }
            Err(err) if err.kind() == std::io::ErrorKind::Interrupted => {}
            Err(err) => return Err(Error::Io(err)),
        }
    }
    Ok(got == buf.len())
}

#[cfg(unix)]
fn wait_ipc_readable(fd: i32) -> Result<()> {
    let mut pfd = libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: bounded poll slice on the IPC read end.
    let rc = unsafe { libc::poll(&mut pfd, 1, 50) };
    if rc < 0 {
        let err = std::io::Error::last_os_error();
        if err.raw_os_error() == Some(libc::EINTR) {
            return Ok(());
        }
        return Err(Error::Io(err));
    }
    Ok(())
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
