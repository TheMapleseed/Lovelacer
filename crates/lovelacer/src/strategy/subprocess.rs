//! Default strategy: isolate units in a subprocess; kill and restart on fault.

use super::{FaultEvent, HealContext, HealStrategy, StrategyOutcome};
#[cfg(windows)]
use crate::WORKER_AUTH_HANDLE_ENV;
#[cfg(all(not(unix), not(windows)))]
use crate::WORKER_ENV;
use crate::config::StrategyKind;
use crate::error::{Error, Result};
use crate::fault::{Fault, FaultKind};
use crate::unit::{self, take_reported};
use crate::{WORKER_AUTH_MAGIC, WORKER_AUTH_RECORD_LEN, WORKER_AUTH_TOKEN_LEN};
#[cfg(unix)]
use crate::{WORKER_AUTH_FD_ENV, WORKER_ENV, WORKER_IPC_FD_ENV};
#[cfg(windows)]
use crate::WORKER_ENV;
#[cfg(all(not(unix), not(windows)))]
use crate::WORKER_ENV;
#[cfg(unix)]
use std::io::Read;
#[cfg(unix)]
use std::io::Write;
use std::path::PathBuf;
#[cfg(unix)]
use std::process::{Child, Command, Stdio};
use std::process::ExitStatus;
#[cfg(any(unix, windows))]
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

/// Serializes pipe create / CLOEXEC clear / spawn so a concurrent fork cannot
/// inherit auth/IPC FDs during the macOS (non-pipe2) window.
#[cfg(unix)]
static WORKER_SPAWN_LOCK: Mutex<()> = Mutex::new(());

/// Serializes auth-HANDLE inherit bit + CreateProcess so a concurrent spawn
/// cannot inherit the auth read HANDLE mid-window.
#[cfg(windows)]
static WORKER_SPAWN_LOCK: Mutex<()> = Mutex::new(());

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
        {
            use std::os::unix::process::CommandExt;
            // SAFETY: process_group(0) is a standard Unix spawn attribute.
            command.process_group(0);
            let keep = KeepWorkerFds {
                auth: auth_fd,
                ipc: writer_fd,
            };
            // SAFETY: pre_exec runs only in the child after fork: clear CLOEXEC
            // on auth/IPC so they survive exec, then close surplus FDs.
            unsafe {
                command.pre_exec(move || prepare_worker_fds(keep));
            }
        }

        let mut child = command.spawn().map_err(Error::Io)?;
        // Open pidfd immediately after spawn while the PID still refers to
        // this child, so hang-kill cannot race a recycled PID.
        #[cfg(target_os = "linux")]
        let pidfd = open_linux_pidfd(child.id());
        #[cfg(not(target_os = "linux"))]
        let pidfd: Option<OwnedFd> = None;
        let start_tick = unix_pid_start_tick(child.id() as libc::pid_t);

        // Parent closes writer so EOF is visible when the child exits.
        drop(writer);
        drop(auth_reader);
        drop(_spawn_guard);

        let wait = wait_child_with_hang_policy(
            &mut child,
            HangWaitParams {
                hang_timeout: params.hang_timeout,
                kill_grace: params.kill_grace,
                pidfd: pidfd.as_ref(),
                start_tick,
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
        let wait = wait_windows_child_with_hang_policy(
            &mut child,
            params.hang_timeout,
            params.kill_grace,
        )?;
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
    /// Linux pidfd opened at spawn (held across wait/kill).
    pidfd: Option<&'a OwnedFd>,
    /// Kernel start tick captured at spawn (PID-reuse defense on non-pidfd hosts).
    start_tick: Option<u64>,
}

#[cfg(unix)]
fn wait_child_with_hang_policy(
    child: &mut Child,
    params: HangWaitParams<'_>,
) -> Result<WaitOutcome> {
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
    force_kill_child(child, &params)?;
    Ok(WaitOutcome::Hung)
}

#[cfg(unix)]
fn force_kill_child(child: &mut Child, params: &HangWaitParams<'_>) -> Result<()> {
    terminate_unix(
        child,
        KillChildParams {
            kill_grace: params.kill_grace,
            pidfd: params.pidfd,
            start_tick: params.start_tick,
        },
    )
}

/// Parameters for Unix terminate.
#[cfg(unix)]
struct KillChildParams<'a> {
    kill_grace: Duration,
    /// Held from spawn on Linux; unused on other Unix targets.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pidfd: Option<&'a OwnedFd>,
    /// Spawn-time kernel start tick for PID-reuse checks.
    start_tick: Option<u64>,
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
    #[cfg(unix)]
    {
        // SAFETY: getpid has no preconditions.
        unsafe { libc::getpid() as u32 }
    }
    #[cfg(windows)]
    {
        // SAFETY: kernel32 GetCurrentProcessId.
        unsafe extern "system" {
            fn GetCurrentProcessId() -> u32;
        }
        unsafe { GetCurrentProcessId() }
    }
    #[cfg(all(not(unix), not(windows)))]
    {
        0
    }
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
        fn ConvertSidToStringSidW(
            sid: *mut core::ffi::c_void,
            string_sid: *mut *mut u16,
        ) -> i32;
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
    let opened = unsafe {
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token)
    };
    if opened == 0 {
        return Err(Error::Io(std::io::Error::last_os_error()));
    }
    let mut needed = 0u32;
    // SAFETY: size probe for TokenUser.
    let _ = unsafe {
        GetTokenInformation(
            token,
            TOKEN_USER,
            std::ptr::null_mut(),
            0,
            &mut needed,
        )
    };
    if needed == 0 {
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
                let _ = unsafe { GetOverlappedResult(raw, &mut overlapped, &mut transferred, 1) };
                unsafe {
                    let _ = CloseHandle(event);
                }
                return Err(Error::Io(std::io::Error::new(
                    std::io::ErrorKind::TimedOut,
                    "worker auth named-pipe connect timed out",
                )));
            }
            if wait != WAIT_OBJECT_0 {
                unsafe {
                    let _ = CloseHandle(event);
                }
                return Err(Error::Io(std::io::Error::last_os_error()));
            }
            let mut transferred = 0u32;
            // SAFETY: complete the overlapped connect.
            let done = unsafe { GetOverlappedResult(raw, &mut overlapped, &mut transferred, 0) };
            if done == 0 {
                unsafe {
                    let _ = CloseHandle(event);
                }
                return Err(Error::Io(std::io::Error::last_os_error()));
            }
        } else if err != ERROR_PIPE_CONNECTED {
            unsafe {
                let _ = CloseHandle(event);
            }
            return Err(Error::Io(std::io::Error::from_raw_os_error(err as i32)));
        }
    }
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
            unsafe {
                let _ = CloseHandle(write_event);
            }
            return Err(Error::Io(std::io::Error::from_raw_os_error(err as i32)));
        }
        // SAFETY: wait for the auth record write to finish.
        let wait = unsafe { WaitForSingleObject(write_event, 5_000) };
        if wait != WAIT_OBJECT_0 {
            let _ = unsafe { CancelIoEx(raw, &mut write_ov) };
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
            unsafe {
                let _ = CloseHandle(write_event);
            }
            return Err(Error::Io(std::io::Error::last_os_error()));
        }
    }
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
        fn CloseHandle(h_object: RawHandle) -> i32;
    }

    const STD_ERROR_HANDLE: u32 = 0xFFFF_FFF4; // (u32)-12
    const HANDLE_FLAG_INHERIT: u32 = 0x0000_0001;
    const STARTF_USESTDHANDLES: u32 = 0x0000_0100;
    const EXTENDED_STARTUPINFO_PRESENT: u32 = 0x0008_0000;
    const CREATE_UNICODE_ENVIRONMENT: u32 = 0x0000_0400;
    const PROC_THREAD_ATTRIBUTE_HANDLE_LIST: usize = 0x0002_0002;
    const INVALID_HANDLE_VALUE: isize = -1;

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
    let _ = unsafe {
        InitializeProcThreadAttributeList(std::ptr::null_mut(), 1, 0, &mut attr_size)
    };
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

    let mut si: StartupInfoExW = unsafe { std::mem::zeroed() };
    si.cb = size_of::<StartupInfoExW>() as u32;
    si.dw_flags = STARTF_USESTDHANDLES;
    si.h_std_input = std::ptr::null_mut();
    si.h_std_output = std::ptr::null_mut();
    si.h_std_error = stderr;
    si.lp_attribute_list = attr_buf.as_mut_ptr().cast();

    let mut pi: ProcessInformation = unsafe { std::mem::zeroed() };
    // SAFETY: CreateProcessW with HANDLE_LIST + Unicode environment.
    let created = unsafe {
        CreateProcessW(
            app.as_ptr(),
            cmd_line.as_mut_ptr(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            1,
            EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT,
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
    // SAFETY: close the primary thread HANDLE; we only wait on the process.
    unsafe {
        let _ = CloseHandle(pi.h_thread);
    }
    // SAFETY: process HANDLE ownership transfers to WindowsChild.
    let process = unsafe { OwnedHandle::from_raw_handle(pi.h_process) };
    Ok(WindowsChild {
        process,
        pid: pi.dw_process_id,
    })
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
fn wait_windows_child_with_hang_policy(
    child: &mut WindowsChild,
    hang_timeout: Duration,
    kill_grace: Duration,
) -> Result<WaitOutcome> {
    if hang_timeout.is_zero() {
        let status = windows_child_wait(child)?;
        return Ok(WaitOutcome::Exited(status));
    }
    let deadline = Instant::now() + hang_timeout;
    let mut iters = 0u32;
    while iters < MAX_HANG_POLL_ITERS {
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
    force_kill_windows_child(child, kill_grace)?;
    Ok(WaitOutcome::Hung)
}

#[cfg(windows)]
fn force_kill_windows_child(child: &mut WindowsChild, kill_grace: Duration) -> Result<()> {
    windows_child_kill(child)?;
    if !kill_grace.is_zero() {
        let deadline = Instant::now() + kill_grace;
        let mut grace_iters = 0u32;
        while grace_iters < MAX_HANG_POLL_ITERS {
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
    const STILL_ACTIVE: u32 = 259;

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
    // SAFETY: process has signaled; read exit code.
    let ok = unsafe { GetExitCodeProcess(handle, &mut code) };
    if ok == 0 {
        return Err(Error::Io(std::io::Error::last_os_error()));
    }
    if code == STILL_ACTIVE {
        return Ok(None);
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

    // SAFETY: TerminateProcess on the worker process HANDLE.
    unsafe extern "system" {
        fn TerminateProcess(h_process: *mut core::ffi::c_void, u_exit_code: u32) -> i32;
    }
    let handle = child.process.as_raw_handle();
    // SAFETY: force-kill hung worker.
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
    // Re-check liveness immediately before signaling to shrink the reuse window.
    if child.try_wait().map_err(Error::Io)?.is_some() {
        return Ok(());
    }

    #[cfg(target_os = "linux")]
    {
        if let Some(fd) = params.pidfd
            && terminate_linux_pidfd(child, params.kill_grace, fd)?
        {
            return Ok(());
        }
    }

    let pid = child.id() as libc::pid_t;
    // Refuse to signal unless this PID is still our direct child with the same
    // kernel start tick captured at spawn (PID-reuse defense).
    if !unix_supervisor_owns_child(pid, params.start_tick) {
        let _ = child.try_wait().map_err(Error::Io)?;
        return Ok(());
    }
    if !unix_supervisor_owns_child(pid, params.start_tick) {
        let _ = child.try_wait().map_err(Error::Io)?;
        return Ok(());
    }
    // Signal only the process group created at spawn (`process_group(0)`).
    // SAFETY: negative pgid signals the worker's group created at spawn.
    let _ = unsafe { libc::kill(-pid, libc::SIGTERM) };

    let grace_deadline = Instant::now() + params.kill_grace;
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
    if unix_supervisor_owns_child(pid, params.start_tick)
        && unix_supervisor_owns_child(pid, params.start_tick)
    {
        // SAFETY: escalate only to the worker process group created at spawn.
        let _ = unsafe { libc::kill(-pid, libc::SIGKILL) };
    }
    let _ = child.wait();
    Ok(())
}

/// True when `pid` is still our child and matches the spawn-time start tick.
#[cfg(unix)]
fn unix_supervisor_owns_child(pid: libc::pid_t, start_tick: Option<u64>) -> bool {
    if !unix_supervisor_owns_pid(pid) {
        return false;
    }
    // Linux/macOS/FreeBSD expose a start identity — refuse kill without it.
    #[cfg(any(target_os = "linux", target_os = "macos", target_os = "freebsd"))]
    let tick_required = true;
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "freebsd")))]
    let tick_required = false;
    let Some(expected) = start_tick else {
        // No start-tick oracle on exotic Unix: ppid/waitid alone.
        return !tick_required;
    };
    matches!(unix_pid_start_tick(pid), Some(got) if got == expected)
}

/// True when `pid` is still a live process parented by this supervisor.
#[cfg(unix)]
fn unix_supervisor_owns_pid(pid: libc::pid_t) -> bool {
    if pid <= 0 {
        return false;
    }
    // SAFETY: existence probe; EPERM still means the PID is live.
    let exists = unsafe { libc::kill(pid, 0) };
    if exists != 0 {
        let err = std::io::Error::last_os_error();
        if err.raw_os_error() != Some(libc::EPERM) {
            return false;
        }
    }
    // Prefer a real ppid oracle when available.
    if let Some(ppid) = unix_pid_ppid(pid) {
        // SAFETY: getpid has no preconditions.
        let self_pid = unsafe { libc::getpid() };
        return ppid == self_pid;
    }
    // Other Unix: waitid WNOWAIT confirms child ownership without reaping.
    unix_waitid_owns_child(pid)
}

/// Kernel start identity for `pid` (PID-reuse defense alongside ppid/waitid).
///
/// - Linux: `/proc/<pid>/stat` field 22 (starttime)
/// - macOS: `proc_bsdinfo` `pbi_start_tvsec`/`pbi_start_tvusec`
/// - FreeBSD: `kinfo_proc.ki_start`
#[cfg(unix)]
fn unix_pid_start_tick(pid: libc::pid_t) -> Option<u64> {
    #[cfg(target_os = "linux")]
    {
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
    #[cfg(target_os = "macos")]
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
        let sec = u64::from_ne_bytes(buf[START_SEC_OFFSET..START_SEC_OFFSET + 8].try_into().ok()?);
        let usec =
            u64::from_ne_bytes(buf[START_USEC_OFFSET..START_USEC_OFFSET + 8].try_into().ok()?);
        Some(sec.saturating_mul(1_000_000).saturating_add(usec.min(999_999)))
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
        Some(sec.saturating_mul(1_000_000).saturating_add(usec.min(999_999)))
    }
    #[cfg(all(
        unix,
        not(any(target_os = "linux", target_os = "macos", target_os = "freebsd"))
    ))]
    {
        let _ = pid;
        None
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

#[cfg(target_os = "linux")]
fn unix_pid_ppid(pid: libc::pid_t) -> Option<libc::pid_t> {
    let text = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let close = text.rfind(')')?;
    let rest = text.get(close.saturating_add(2)..)?;
    let mut fields = rest.split_whitespace();
    let _state = fields.next()?;
    let ppid = fields.next()?.parse::<libc::pid_t>().ok()?;
    Some(ppid)
}

#[cfg(target_os = "macos")]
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

#[cfg(all(
    unix,
    not(any(target_os = "linux", target_os = "macos", target_os = "freebsd"))
))]
fn unix_pid_ppid(_pid: libc::pid_t) -> Option<libc::pid_t> {
    // No dedicated ppid oracle; [`unix_supervisor_owns_pid`] falls back to waitid.
    None
}

/// FDs the worker child must keep across `pre_exec` surplus-FD scrubbing.
#[cfg(unix)]
#[derive(Clone, Copy)]
struct KeepWorkerFds {
    auth: i32,
    ipc: i32,
}

/// In the worker child: clear CLOEXEC on auth/IPC, then close surplus FDs.
#[cfg(unix)]
fn prepare_worker_fds(keep: KeepWorkerFds) -> std::io::Result<()> {
    clear_cloexec_io(keep.auth)?;
    clear_cloexec_io(keep.ipc)?;
    // SAFETY: sysconf query for OPEN_MAX; negative means use a bounded fallback.
    let open_max = unsafe { libc::sysconf(libc::_SC_OPEN_MAX) };
    let limit = if open_max > 0 {
        open_max.min(65_536) as i32
    } else {
        1_024
    };
    let mut fd = 3i32;
    while fd < limit {
        if fd != keep.auth && fd != keep.ipc {
            // SAFETY: best-effort close of a surplus FD number in the child.
            let _ = unsafe { libc::close(fd) };
        }
        fd = fd.saturating_add(1);
    }
    Ok(())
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
#[cfg(target_os = "linux")]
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

/// Linux pidfd-based terminate using an FD opened at spawn.
#[cfg(target_os = "linux")]
fn terminate_linux_pidfd(child: &mut Child, kill_grace: Duration, pidfd: &OwnedFd) -> Result<bool> {
    let fd = pidfd.as_raw_fd();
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
    let grace_deadline = Instant::now() + kill_grace;
    let mut grace_iters = 0u32;
    while grace_iters < MAX_HANG_POLL_ITERS {
        grace_iters = grace_iters.saturating_add(1);
        if child.try_wait().map_err(Error::Io)?.is_some() {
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
    let _ = child.wait();
    Ok(true)
}

#[cfg(unix)]
fn unix_pipe() -> Result<(OwnedFd, OwnedFd)> {
    let mut fds = [0i32; 2];
    // Prefer pipe2(O_CLOEXEC) so a concurrent fork cannot inherit these FDs
    // before pre_exec scrub / clear_cloexec for the intended inherit set.
    // Linux/BSD expose pipe2 via `libc`; Apple SDKs have pipe2 but the crate
    // does not always re-export it, so call it directly there.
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

#[cfg(unix)]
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
