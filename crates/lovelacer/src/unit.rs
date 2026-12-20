//! Named heal units and cross-process worker entry.

#[cfg(windows)]
use crate::WORKER_AUTH_HANDLE_ENV;
#[cfg(windows)]
use crate::WORKER_IPC_FD_ENV;
#[cfg(all(not(unix), not(windows)))]
use crate::WORKER_IPC_FD_ENV;
use crate::error::{Error, Result};
#[cfg(unix)]
use crate::{MAX_IPC_FAULT_BYTES, WORKER_AUTH_FD_ENV, WORKER_IPC_FD_ENV, WORKER_NOTIFY_FD_ENV};
use crate::{
    WORKER_AUTH_MAGIC, WORKER_AUTH_PID_LEN, WORKER_AUTH_RECORD_LEN, WORKER_AUTH_TOKEN_LEN,
    WORKER_ENV,
};
use std::collections::HashMap;
use std::io;
#[cfg(unix)]
use std::io::{Read, Write};
#[cfg(unix)]
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// Bound on blocking worker-auth reads (Power of 10 Rule 2 / hang DoS).
const AUTH_READ_TIMEOUT: Duration = Duration::from_millis(250);

/// Stable identifier for a protected unit.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct UnitId(pub String);

impl UnitId {
    /// Create a unit id from a string-like value.
    pub fn new(name: impl Into<String>) -> Self {
        Self(name.into())
    }

    /// Borrow the underlying name.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<&str> for UnitId {
    fn from(value: &str) -> Self {
        Self::new(value)
    }
}

impl From<String> for UnitId {
    fn from(value: String) -> Self {
        Self::new(value)
    }
}

impl std::fmt::Display for UnitId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Entry point signature for a registered Rust unit.
///
/// Returns `Ok(())` on success. Returning `Err(message)` reports a soft fault
/// that the supervisor treats as [`crate::FaultKind::Reported`].
pub type UnitFn = fn() -> std::result::Result<(), String>;

/// C-compatible unit entry: return `0` on success, non-zero on reported fault.
pub type CUnitFn = unsafe extern "C" fn(userdata: *mut std::ffi::c_void) -> i32;

/// A unit discovered via `inventory` or registered at runtime.
#[derive(Clone)]
pub struct RegisteredUnit {
    /// Unit name.
    pub name: &'static str,
    /// Rust entry point, if this unit was registered from Rust.
    pub rust_fn: Option<UnitFn>,
}

inventory::collect!(RegisteredUnit);

/// Parameters for registering a Rust unit (≤2 args including ``self``).
pub struct RustUnitRegistration {
    /// Unit name.
    pub name: String,
    /// Entry point.
    pub entry: UnitFn,
}

/// Parameters for registering a C unit (≤2 args including ``self``).
pub struct CUnitRegistration {
    /// Unit name.
    pub name: String,
    /// C entry point.
    pub entry: CUnitFn,
    /// Opaque userdata pointer for ``entry``.
    pub userdata: *mut std::ffi::c_void,
}

/// Runtime registry for units registered after process start (notably C FFI).
#[derive(Default)]
pub struct UnitRegistry {
    rust: HashMap<String, UnitFn>,
    c_units: HashMap<String, (CUnitFn, usize)>,
}

impl UnitRegistry {
    /// Create an empty registry.
    pub fn new() -> Self {
        Self::default()
    }

    /// Register a Rust unit by name.
    pub fn register_rust(&mut self, registration: RustUnitRegistration) {
        self.rust.insert(registration.name, registration.entry);
    }

    /// Register a C unit by name. `userdata` is stored as an opaque address.
    ///
    /// # Safety
    ///
    /// `userdata` must remain valid for every invocation of `entry` for the
    /// lifetime of this registry (and any child that inherits the pointer via
    /// re-exec of the same image with the same address space layout — C hosts
    /// must pass only process-global or static userdata when using subprocess
    /// supervision).
    pub unsafe fn register_c(&mut self, registration: CUnitRegistration) {
        self.c_units.insert(
            registration.name,
            (registration.entry, registration.userdata as usize),
        );
    }

    /// Look up and run a unit by name.
    pub fn run(&self, name: &str) -> Result<()> {
        if let Some(f) = self.rust.get(name) {
            return f().map_err(Error::from_reported);
        }
        if let Some((f, ud)) = self.c_units.get(name) {
            // SAFETY: caller promised userdata validity at registration.
            let code = unsafe { f(*ud as *mut std::ffi::c_void) };
            if code == 0 {
                return Ok(());
            }
            return Err(Error::from_reported(format!(
                "C unit '{name}' returned {code}"
            )));
        }
        // Fall back to inventory-submitted units.
        for unit in inventory::iter::<RegisteredUnit> {
            if unit.name == name {
                if let Some(f) = unit.rust_fn {
                    return f().map_err(Error::from_reported);
                }
            }
        }
        Err(Error::UnknownUnit(name.to_string()))
    }

    /// Whether a unit name is known.
    pub fn contains(&self, name: &str) -> bool {
        if self.rust.contains_key(name) || self.c_units.contains_key(name) {
            return true;
        }
        inventory::iter::<RegisteredUnit>
            .into_iter()
            .any(|u| u.name == name)
    }
}

impl Error {
    fn from_reported(message: String) -> Self {
        // Soft faults are represented as BudgetExhausted only after restarts;
        // at the unit boundary we use InvalidArgument-free dedicated path via Fault.
        // Engine maps this via a dedicated Reported marker using Internal with prefix.
        Error::Internal(format!("reported:{message}"))
    }
}

/// Parse a soft-fault message out of [`Error::Internal`] reported marker.
pub(crate) fn take_reported(err: &Error) -> Option<&str> {
    match err {
        Error::Internal(s) => s.strip_prefix("reported:"),
        _ => None,
    }
}

static GLOBAL_UNITS: OnceLock<Mutex<UnitRegistry>> = OnceLock::new();

fn global_units() -> &'static Mutex<UnitRegistry> {
    GLOBAL_UNITS.get_or_init(|| Mutex::new(UnitRegistry::new()))
}

/// Register a Rust unit in the process-global registry.
pub fn register_unit(name: impl Into<String>, entry: UnitFn) {
    let mut guard = global_units()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    guard.register_rust(RustUnitRegistration {
        name: name.into(),
        entry,
    });
}

/// Register a C unit in the process-global registry.
///
/// # Safety
///
/// See [`UnitRegistry::register_c`].
pub unsafe fn register_c_unit(registration: CUnitRegistration) {
    let mut guard = global_units()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    // SAFETY: forwarded to UnitRegistry::register_c with the same contract.
    unsafe { guard.register_c(registration) };
}

/// Run a unit from the global registry (and inventory).
pub fn run_registered(name: &str) -> Result<()> {
    let guard = global_units()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    guard.run(name)
}

/// Discover inventory-registered unit names.
pub fn discover_units() -> Vec<&'static str> {
    inventory::iter::<RegisteredUnit>
        .into_iter()
        .map(|u| u.name)
        .collect()
}

/// If this process was spawned as a Lovelacer worker, run the named unit and exit.
///
/// Call this early in `main` (Rust) or from `lovelacer_init` (C). Returns `true`
/// if the process was a worker and has already exited (unreachable to callers
/// that check the return after exit — this function calls `process::exit`).
pub fn try_run_as_worker() -> bool {
    let Ok(name) = std::env::var(WORKER_ENV) else {
        return false;
    };
    if name.is_empty() {
        return false;
    }
    // Soft fail (ignore WORKER): absent/unusable channel, read timeout, or
    // supervisor-pid mismatch (env spoof / hang DoS). Hard fail (exit 127):
    // we are the intended child (ppid matches) but the record is corrupt.
    match verify_worker_auth() {
        Ok(()) => {}
        Err(AuthVerifyError::Soft(msg)) => {
            // A process that inherited the supervisor auth channel is a worker.
            // Soft-fail must not fall through to host `main` and exit 0.
            if !worker_auth_absent() {
                eprintln!("lovelacer worker auth failed: {msg}");
                worker_process_exit(127);
            }
            eprintln!("lovelacer: ignoring {WORKER_ENV} ({msg})");
            return false;
        }
        Err(AuthVerifyError::Hard(msg)) => {
            eprintln!("lovelacer worker auth failed: {msg}");
            worker_process_exit(127);
        }
    }

    // After exec the supervisor cleared CLOEXEC so AUTH/IPC survived. Restore
    // CLOEXEC before the unit runs so grandchildren cannot inherit the IPC
    // write end (which would stall the supervisor's post-exit drain).
    if let Err(err) = cloak_worker_channel_fds() {
        eprintln!("lovelacer worker channel cloak failed: {err}");
        worker_process_exit(127);
    }
    #[cfg(unix)]
    install_fork_notify();
    #[cfg(unix)]
    stop_until_supervisor_tracks();

    let result = run_registered(&name);
    let code = match &result {
        Ok(()) => 0,
        Err(err) => {
            if let Some(msg) = take_reported(err) {
                let _ = write_ipc_fault(msg);
                1
            } else {
                let _ = write_ipc_fault(&err.to_string());
                2
            }
        }
    };
    // Worker children must terminate after one unit run; the supervisor interprets
    // the exit status. This is the only allowed process::exit in the host layer.
    worker_process_exit(code);
}

/// Exit the worker process with a status code visible to the supervisor.
#[allow(clippy::exit)]
fn worker_process_exit(code: i32) -> ! {
    std::process::exit(code);
}

/// Worker-auth failure class: soft continues the host; hard exits the child.
enum AuthVerifyError {
    Soft(String),
    Hard(String),
}

impl AuthVerifyError {
    fn soft(msg: impl Into<String>) -> Self {
        Self::Soft(msg.into())
    }

    fn hard(msg: impl Into<String>) -> Self {
        Self::Hard(msg.into())
    }
}

type AuthResult = std::result::Result<(), AuthVerifyError>;

fn map_auth_io(err: Error) -> AuthVerifyError {
    match err {
        Error::Io(io_err) if io_err.kind() == io::ErrorKind::TimedOut => {
            AuthVerifyError::soft("worker auth read timed out")
        }
        Error::InvalidArgument(msg) => AuthVerifyError::soft(msg),
        other => AuthVerifyError::soft(other.to_string()),
    }
}

fn worker_auth_absent() -> bool {
    #[cfg(unix)]
    {
        std::env::var_os(WORKER_AUTH_FD_ENV).is_none()
    }
    #[cfg(windows)]
    {
        std::env::var_os(WORKER_AUTH_HANDLE_ENV).is_none()
    }
    #[cfg(all(not(unix), not(windows)))]
    {
        true
    }
}

/// Duplicate an inherited supervisor channel without taking ownership of `fd`.
#[cfg(unix)]
fn inherited_channel_file(fd: i32) -> Option<std::fs::File> {
    use std::os::fd::BorrowedFd;

    if fd < 0 {
        return None;
    }
    // SAFETY: F_GETFD rejects a closed or spoofed descriptor number.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
    if flags < 0 {
        return None;
    }
    // SAFETY: F_GETFD succeeded, so `fd` is open. `BorrowedFd` does not close
    // it; the duplicate is independently owned.
    let borrowed = unsafe { BorrowedFd::borrow_raw(fd) };
    borrowed.try_clone_to_owned().ok().map(std::fs::File::from)
}

/// True when `file` is a supervisor auth/IPC FIFO or Unix stream socket.
#[cfg(unix)]
fn unix_file_is_supervisor_channel(file: &std::fs::File) -> bool {
    use std::os::unix::fs::FileTypeExt;

    match file.metadata() {
        Ok(meta) => {
            let kind = meta.file_type();
            kind.is_fifo() || kind.is_socket()
        }
        Err(_) => false,
    }
}

/// True when the auth env names a live supervisor pipe/socket (not junk spoof).
fn worker_auth_channel_usable() -> bool {
    #[cfg(unix)]
    {
        let Ok(fd_str) = std::env::var(WORKER_AUTH_FD_ENV) else {
            return false;
        };
        let Ok(fd) = fd_str.parse::<i32>() else {
            return false;
        };
        let Some(file) = inherited_channel_file(fd) else {
            return false;
        };
        unix_file_is_supervisor_channel(&file)
    }
    #[cfg(windows)]
    {
        let Ok(spec) = std::env::var(WORKER_AUTH_HANDLE_ENV) else {
            return false;
        };
        // Named-pipe path from the supervisor (preferred) or legacy HANDLE.
        windows_auth_spec_looks_usable(&spec)
    }
    #[cfg(all(not(unix), not(windows)))]
    {
        false
    }
}

fn verify_worker_auth() -> AuthResult {
    if worker_auth_absent() {
        return Err(AuthVerifyError::soft(
            "worker requires auth channel without supervisor auth",
        ));
    }
    if !worker_auth_channel_usable() {
        return Err(AuthVerifyError::soft(
            "worker auth channel must be a pipe from the supervisor",
        ));
    }
    #[cfg(unix)]
    {
        verify_worker_auth_fd()
    }
    #[cfg(windows)]
    {
        verify_worker_auth_handle()
    }
    #[cfg(all(not(unix), not(windows)))]
    {
        Err(AuthVerifyError::soft(
            "worker auth is not supported on this host",
        ))
    }
}

fn parse_and_check_auth_record(record: &[u8; WORKER_AUTH_RECORD_LEN]) -> AuthResult {
    // Bind to parent first so forged records aimed at the wrong process soft-fail
    // (ignore WORKER) instead of exit(127) DoS.
    let pid_off = WORKER_AUTH_MAGIC.len();
    let pid_end = pid_off.saturating_add(WORKER_AUTH_PID_LEN);
    let Some(pid_bytes) = record.get(pid_off..pid_end) else {
        return Err(AuthVerifyError::soft("auth record shorter than pid"));
    };
    let mut pid_arr = [0u8; 4];
    pid_arr.copy_from_slice(pid_bytes);
    let supervisor_pid = u32::from_le_bytes(pid_arr);
    let Some(parent_pid) = current_parent_pid_u32() else {
        return Err(AuthVerifyError::soft("worker auth supervisor pid mismatch"));
    };
    if parent_pid != supervisor_pid {
        return Err(AuthVerifyError::soft("worker auth supervisor pid mismatch"));
    }
    let Some(magic) = record.get(..WORKER_AUTH_MAGIC.len()) else {
        return Err(AuthVerifyError::hard("auth record shorter than magic"));
    };
    if magic != WORKER_AUTH_MAGIC {
        return Err(AuthVerifyError::hard("worker auth magic mismatch"));
    }
    let tok_off = pid_end;
    let tok_end = tok_off.saturating_add(WORKER_AUTH_TOKEN_LEN);
    let Some(token) = record.get(tok_off..tok_end) else {
        return Err(AuthVerifyError::hard("auth record shorter than token"));
    };
    if token.iter().all(|b| *b == 0) {
        return Err(AuthVerifyError::hard("worker auth token must be non-zero"));
    }
    Ok(())
}

fn current_parent_pid_u32() -> Option<u32> {
    #[cfg(unix)]
    {
        Some(std::os::unix::process::parent_id())
    }
    #[cfg(windows)]
    {
        windows_parent_pid()
    }
    #[cfg(all(not(unix), not(windows)))]
    {
        None
    }
}

#[cfg(windows)]
fn windows_parent_pid() -> Option<u32> {
    use std::mem::size_of;
    use std::os::windows::io::RawHandle;

    #[repr(C)]
    struct ProcessBasicInformation {
        exit_status: usize,
        peb_base_address: *mut core::ffi::c_void,
        affinity_mask: usize,
        base_priority: i32,
        unique_process_id: usize,
        inherited_from_unique_process_id: usize,
    }

    // SAFETY: ntdll / kernel32 process-info APIs.
    unsafe extern "system" {
        fn GetCurrentProcess() -> RawHandle;
        fn NtQueryInformationProcess(
            process: RawHandle,
            info_class: u32,
            info: *mut core::ffi::c_void,
            info_len: u32,
            return_len: *mut u32,
        ) -> i32;
    }
    const PROCESS_BASIC_INFORMATION: u32 = 0;
    let mut info = ProcessBasicInformation {
        exit_status: 0,
        peb_base_address: std::ptr::null_mut(),
        affinity_mask: 0,
        base_priority: 0,
        unique_process_id: 0,
        inherited_from_unique_process_id: 0,
    };
    let mut ret_len = 0u32;
    // SAFETY: NtQueryInformationProcess into a ProcessBasicInformation buffer.
    let status = unsafe {
        NtQueryInformationProcess(
            GetCurrentProcess(),
            PROCESS_BASIC_INFORMATION,
            (&raw mut info).cast(),
            size_of::<ProcessBasicInformation>() as u32,
            &mut ret_len,
        )
    };
    if status < 0 {
        return None;
    }
    u32::try_from(info.inherited_from_unique_process_id).ok()
}

#[cfg(unix)]
fn verify_worker_auth_fd() -> AuthResult {
    use std::os::fd::FromRawFd;

    let fd_str = std::env::var(WORKER_AUTH_FD_ENV).map_err(|_| {
        AuthVerifyError::soft(format!(
            "worker requires {WORKER_AUTH_FD_ENV} without supervisor auth"
        ))
    })?;
    let fd = fd_str
        .parse::<i32>()
        .map_err(|_| AuthVerifyError::soft(format!("invalid {WORKER_AUTH_FD_ENV}")))?;
    if fd < 0 {
        return Err(AuthVerifyError::soft(format!(
            "invalid {WORKER_AUTH_FD_ENV}"
        )));
    }
    let Some(mut channel) = inherited_channel_file(fd) else {
        return Err(AuthVerifyError::soft(
            "worker auth FD must be a pipe/socket from the supervisor",
        ));
    };
    if !unix_file_is_supervisor_channel(&channel) {
        return Err(AuthVerifyError::soft(
            "worker auth FD must be a pipe/socket from the supervisor",
        ));
    }
    let mut record = [0u8; WORKER_AUTH_RECORD_LEN];
    read_exact_timed_unix(&mut channel, &mut record).map_err(map_auth_io)?;
    // Validate pid/magic/token before EOF so spoof soft-fails on pid first.
    parse_and_check_auth_record(&record)?;
    let mut extra = [0u8; 1];
    match read_eof_byte_timed_unix(&mut channel, &mut extra).map_err(map_auth_io)? {
        0 => {}
        _ => {
            return Err(AuthVerifyError::hard("worker auth FD has trailing data"));
        }
    }
    // SAFETY: retain FD until process exit (avoid double-close with inheritance).
    let _kept = std::mem::ManuallyDrop::new(unsafe { std::fs::File::from_raw_fd(fd) });
    Ok(())
}

#[cfg(unix)]
fn read_exact_timed_unix(file: &mut std::fs::File, buf: &mut [u8]) -> Result<()> {
    use std::os::fd::AsRawFd;

    set_nonblock_unix(file.as_raw_fd())?;
    let deadline = Instant::now() + AUTH_READ_TIMEOUT;
    let mut filled = 0usize;
    while filled < buf.len() {
        let Some(dest) = buf.get_mut(filled..) else {
            break;
        };
        match file.read(dest) {
            Ok(0) => {
                return Err(Error::InvalidArgument(
                    "worker auth pipe closed early".into(),
                ));
            }
            Ok(n) => {
                filled = filled.saturating_add(n);
            }
            Err(err)
                if err.kind() == io::ErrorKind::WouldBlock
                    || err.kind() == io::ErrorKind::Interrupted =>
            {
                wait_readable_unix(file.as_raw_fd(), deadline)?;
            }
            Err(err) => return Err(Error::Io(err)),
        }
    }
    Ok(())
}

#[cfg(unix)]
fn read_eof_byte_timed_unix(file: &mut std::fs::File, buf: &mut [u8; 1]) -> Result<usize> {
    use std::os::fd::AsRawFd;

    set_nonblock_unix(file.as_raw_fd())?;
    let deadline = Instant::now() + AUTH_READ_TIMEOUT;
    loop {
        match file.read(buf) {
            Ok(n) => return Ok(n),
            Err(err)
                if err.kind() == io::ErrorKind::WouldBlock
                    || err.kind() == io::ErrorKind::Interrupted =>
            {
                wait_readable_unix(file.as_raw_fd(), deadline)?;
            }
            Err(err) => return Err(Error::Io(err)),
        }
    }
}

#[cfg(unix)]
fn set_nonblock_unix(fd: i32) -> Result<()> {
    // SAFETY: fcntl F_GETFL on the auth FD.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    if flags < 0 {
        return Err(Error::Io(io::Error::last_os_error()));
    }
    // SAFETY: fcntl F_SETFL with O_NONBLOCK.
    let rc = unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) };
    if rc != 0 {
        return Err(Error::Io(io::Error::last_os_error()));
    }
    Ok(())
}

#[cfg(unix)]
fn wait_readable_unix(fd: i32, deadline: Instant) -> Result<()> {
    let now = Instant::now();
    if now >= deadline {
        return Err(Error::InvalidArgument("worker auth read timed out".into()));
    }
    let remain = deadline.saturating_duration_since(now);
    let ms = i32::try_from(remain.as_millis().min(i32::MAX as u128)).unwrap_or(i32::MAX);
    let mut pfd = libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: poll on one FD until readable or timeout.
    let pr = unsafe { libc::poll(&mut pfd, 1, ms) };
    if pr == 0 {
        return Err(Error::InvalidArgument("worker auth read timed out".into()));
    }
    if pr < 0 {
        let err = io::Error::last_os_error();
        if err.raw_os_error() == Some(libc::EINTR) {
            return Ok(());
        }
        return Err(Error::Io(err));
    }
    Ok(())
}

#[cfg(windows)]
fn windows_auth_spec_looks_usable(spec: &str) -> bool {
    if windows_auth_is_named_pipe_path(spec) {
        return spec.len() >= 12 && spec.len() <= 256;
    }
    let Ok(handle_val) = spec.parse::<usize>() else {
        return false;
    };
    handle_val != 0 && handle_val != usize::MAX
}

#[cfg(windows)]
fn windows_auth_is_named_pipe_path(spec: &str) -> bool {
    let bytes = spec.as_bytes();
    // `\\.\pipe\` or `//./pipe/` (forward-slash variant).
    bytes.starts_with(br"\\.\pipe\") || bytes.starts_with(br"//./pipe/")
}

#[cfg(windows)]
fn verify_worker_auth_handle() -> AuthResult {
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle, RawHandle};

    // SAFETY: kernel32 open / type probe for auth channel.
    unsafe extern "system" {
        fn CreateFileW(
            lp_file_name: *const u16,
            dw_desired_access: u32,
            dw_share_mode: u32,
            lp_security_attributes: *mut core::ffi::c_void,
            dw_creation_disposition: u32,
            dw_flags_and_attributes: u32,
            h_template_file: RawHandle,
        ) -> RawHandle;
        fn GetFileType(h_file: RawHandle) -> u32;
    }
    const FILE_TYPE_PIPE: u32 = 0x0003;
    const GENERIC_READ: u32 = 0x8000_0000;
    const FILE_SHARE_READ: u32 = 0x0000_0001;
    const FILE_SHARE_WRITE: u32 = 0x0000_0002;
    const OPEN_EXISTING: u32 = 3;
    const INVALID_HANDLE_VALUE: isize = -1;

    let spec = std::env::var(WORKER_AUTH_HANDLE_ENV).map_err(|_| {
        AuthVerifyError::soft(format!(
            "worker requires {WORKER_AUTH_HANDLE_ENV} without supervisor auth"
        ))
    })?;

    let named = windows_auth_is_named_pipe_path(&spec);
    let owned_named = if named {
        use std::os::windows::ffi::OsStrExt;
        let wide: Vec<u16> = std::ffi::OsStr::new(&spec)
            .encode_wide()
            .chain(core::iter::once(0))
            .collect();
        // SAFETY: open the supervisor named pipe by path (no inherit).
        let raw = unsafe {
            CreateFileW(
                wide.as_ptr(),
                GENERIC_READ,
                FILE_SHARE_READ | FILE_SHARE_WRITE,
                std::ptr::null_mut(),
                OPEN_EXISTING,
                0,
                std::ptr::null_mut(),
            )
        };
        if raw.is_null() || raw as isize == INVALID_HANDLE_VALUE {
            return Err(AuthVerifyError::soft("worker auth named pipe open failed"));
        }
        // SAFETY: CreateFileW returned a HANDLE we own.
        Some(unsafe { OwnedHandle::from_raw_handle(raw) })
    } else {
        None
    };

    let raw = if let Some(handle) = owned_named.as_ref() {
        handle.as_raw_handle()
    } else {
        let handle_val = spec
            .parse::<usize>()
            .map_err(|_| AuthVerifyError::soft(format!("invalid {WORKER_AUTH_HANDLE_ENV}")))?;
        if handle_val == 0 || handle_val == usize::MAX {
            return Err(AuthVerifyError::soft(format!(
                "invalid {WORKER_AUTH_HANDLE_ENV}"
            )));
        }
        // Legacy numeric HANDLE: borrow only. A spoofed value must not be
        // wrapped in OwnedHandle, or a failed auth would CloseHandle it.
        handle_val as RawHandle
    };

    // SAFETY: GetFileType on the auth channel HANDLE.
    let file_type = unsafe { GetFileType(raw) };
    if file_type != FILE_TYPE_PIPE {
        return Err(AuthVerifyError::soft(
            "worker auth channel must be a pipe from the supervisor",
        ));
    }
    let mut record = [0u8; WORKER_AUTH_RECORD_LEN];
    read_exact_timed_windows(raw, &mut record).map_err(map_auth_io)?;
    parse_and_check_auth_record(&record)?;
    let mut extra = [0u8; 1];
    match read_eof_timed_windows(raw, &mut extra).map_err(map_auth_io)? {
        0 => {}
        _ => {
            return Err(AuthVerifyError::hard(
                "worker auth handle has trailing data",
            ));
        }
    }
    // Named-pipe OwnedHandle drops after verification. A legacy numeric
    // HANDLE stays open for the worker lifetime and is never closed here.
    let _ = owned_named;
    Ok(())
}

#[cfg(windows)]
fn read_exact_timed_windows(handle: std::os::windows::io::RawHandle, buf: &mut [u8]) -> Result<()> {
    use std::os::windows::io::RawHandle;
    // SAFETY: kernel32 PeekNamedPipe / ReadFile for timed pipe reads.
    unsafe extern "system" {
        fn PeekNamedPipe(
            h_named_pipe: RawHandle,
            lp_buffer: *mut core::ffi::c_void,
            n_buffer_size: u32,
            lp_bytes_read: *mut u32,
            lp_total_bytes_avail: *mut u32,
            lp_bytes_left_this_message: *mut u32,
        ) -> i32;
        fn ReadFile(
            h_file: RawHandle,
            lp_buffer: *mut core::ffi::c_void,
            n_number_of_bytes_to_read: u32,
            lp_number_of_bytes_read: *mut u32,
            lp_overlapped: *mut core::ffi::c_void,
        ) -> i32;
    }
    let deadline = Instant::now() + AUTH_READ_TIMEOUT;
    let mut filled = 0usize;
    while filled < buf.len() {
        let mut avail = 0u32;
        // SAFETY: PeekNamedPipe on the inherited auth HANDLE.
        let peek_ok = unsafe {
            PeekNamedPipe(
                handle,
                std::ptr::null_mut(),
                0,
                std::ptr::null_mut(),
                &mut avail,
                std::ptr::null_mut(),
            )
        };
        if peek_ok == 0 {
            return Err(Error::Io(io::Error::last_os_error()));
        }
        if avail == 0 {
            if Instant::now() >= deadline {
                return Err(Error::InvalidArgument("worker auth read timed out".into()));
            }
            std::thread::sleep(Duration::from_millis(5));
            continue;
        }
        let Some(dest) = buf.get_mut(filled..) else {
            break;
        };
        let want = (dest.len() as u32).min(avail);
        let mut got = 0u32;
        // SAFETY: ReadFile into the remaining auth buffer.
        let read_ok = unsafe {
            ReadFile(
                handle,
                dest.as_mut_ptr().cast(),
                want,
                &mut got,
                std::ptr::null_mut(),
            )
        };
        if read_ok == 0 {
            return Err(Error::Io(io::Error::last_os_error()));
        }
        if got == 0 {
            return Err(Error::InvalidArgument(
                "worker auth pipe closed early".into(),
            ));
        }
        filled = filled.saturating_add(got as usize);
    }
    Ok(())
}

#[cfg(windows)]
fn read_eof_timed_windows(
    handle: std::os::windows::io::RawHandle,
    buf: &mut [u8; 1],
) -> Result<usize> {
    use std::os::windows::io::RawHandle;
    // SAFETY: kernel32 PeekNamedPipe / ReadFile for EOF probe.
    unsafe extern "system" {
        fn PeekNamedPipe(
            h_named_pipe: RawHandle,
            lp_buffer: *mut core::ffi::c_void,
            n_buffer_size: u32,
            lp_bytes_read: *mut u32,
            lp_total_bytes_avail: *mut u32,
            lp_bytes_left_this_message: *mut u32,
        ) -> i32;
        fn ReadFile(
            h_file: RawHandle,
            lp_buffer: *mut core::ffi::c_void,
            n_number_of_bytes_to_read: u32,
            lp_number_of_bytes_read: *mut u32,
            lp_overlapped: *mut core::ffi::c_void,
        ) -> i32;
    }
    // Writer is closed before spawn; require a full quiet period of empty peeks
    // (or PeekNamedPipe failure) before treating the stream as EOF — never a
    // single short no-data pause.
    let deadline = Instant::now() + AUTH_READ_TIMEOUT;
    let mut empty_streak_ms = 0u32;
    const EOF_QUIET_MS: u32 = 40;
    loop {
        let mut avail = 0u32;
        // SAFETY: PeekNamedPipe availability check.
        let peek_ok = unsafe {
            PeekNamedPipe(
                handle,
                std::ptr::null_mut(),
                0,
                std::ptr::null_mut(),
                &mut avail,
                std::ptr::null_mut(),
            )
        };
        if peek_ok == 0 {
            return Ok(0);
        }
        if avail == 0 {
            empty_streak_ms = empty_streak_ms.saturating_add(5);
            if empty_streak_ms >= EOF_QUIET_MS || Instant::now() >= deadline {
                return Ok(0);
            }
            std::thread::sleep(Duration::from_millis(5));
            continue;
        }
        let mut got = 0u32;
        // SAFETY: ReadFile one byte of trailing data if present.
        let read_ok = unsafe {
            ReadFile(
                handle,
                buf.as_mut_ptr().cast(),
                1,
                &mut got,
                std::ptr::null_mut(),
            )
        };
        if read_ok == 0 {
            return Ok(0);
        }
        return Ok(got as usize);
    }
}

/// Set FD_CLOEXEC on inherited AUTH/IPC channels after worker startup.
fn cloak_worker_channel_fds() -> Result<()> {
    #[cfg(unix)]
    {
        cloak_env_fd(WORKER_AUTH_FD_ENV)?;
        cloak_env_fd(WORKER_IPC_FD_ENV)?;
    }
    Ok(())
}

#[cfg(unix)]
static FORK_NOTIFY_FD: AtomicI32 = AtomicI32::new(-1);

/// Stop until the supervisor has armed descendant tracking and sends SIGCONT.
#[cfg(unix)]
fn stop_until_supervisor_tracks() {
    // SAFETY: the worker stops itself after auth so the supervisor can arm
    // fork/cgroup tracking before the unit runs.
    unsafe {
        libc::raise(libc::SIGSTOP);
    }
}

/// Record every `fork` descendant with the supervisor before the child runs.
#[cfg(unix)]
fn install_fork_notify() {
    let Ok(fd_str) = std::env::var(WORKER_NOTIFY_FD_ENV) else {
        return;
    };
    let Ok(fd) = fd_str.parse::<i32>() else {
        return;
    };
    if fd < 0 {
        return;
    }
    // SAFETY: fcntl F_GETFD on the inherited notify FD.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
    if flags < 0 {
        return;
    }
    // Leave the notify pipe inheritable across `exec` so `posix_spawn`
    // descendants remain visible until they close inherited FDs. AUTH/IPC
    // stay CLOEXEC so a grandchild cannot stall the supervisor drain.
    // SAFETY: fcntl F_SETFD clearing CLOEXEC on the inherited notify FD.
    let rc = unsafe { libc::fcntl(fd, libc::F_SETFD, flags & !libc::FD_CLOEXEC) };
    if rc != 0 {
        return;
    }
    FORK_NOTIFY_FD.store(fd, Ordering::SeqCst);
    // SAFETY: pthread_atfork child hook only writes this process's pid.
    let _ = unsafe { libc::pthread_atfork(None, None, Some(notify_forked_child)) };
}

#[cfg(unix)]
extern "C" fn notify_forked_child() {
    let fd = FORK_NOTIFY_FD.load(Ordering::SeqCst);
    if fd < 0 {
        return;
    }
    // SAFETY: getpid has no preconditions.
    let pid = unsafe { libc::getpid() };
    let tick = signal_safe_start_tick(pid).unwrap_or(0);
    let mut msg = [0u8; 12];
    msg[..4].copy_from_slice(&pid.to_le_bytes());
    msg[4..].copy_from_slice(&tick.to_le_bytes());
    // SAFETY: write of a PIPE_BUF-sized notify record from the atfork child.
    let _ = unsafe { libc::write(fd, msg.as_ptr().cast(), msg.len()) };
}

/// Async-signal-safe start tick for the atfork child (no heap allocation).
#[cfg(unix)]
fn signal_safe_start_tick(pid: libc::pid_t) -> Option<u64> {
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        let _ = pid;
        let mut path = *b"/proc/self/stat\0";
        // SAFETY: open of /proc/self/stat in the atfork child.
        let fd = unsafe { libc::open(path.as_mut_ptr().cast(), libc::O_RDONLY) };
        if fd < 0 {
            return None;
        }
        let mut buf = [0u8; 512];
        // SAFETY: read the stat line into a stack buffer.
        let n = unsafe { libc::read(fd, buf.as_mut_ptr().cast(), buf.len()) };
        // SAFETY: close the proc fd opened above.
        let _ = unsafe { libc::close(fd) };
        if n <= 0 {
            return None;
        }
        let text = core::str::from_utf8(&buf[..n as usize]).ok()?;
        let close = text.rfind(')')?;
        let rest = text.get(close.saturating_add(2)..)?;
        let mut fields = rest.split_whitespace();
        let mut index = 0usize;
        while index < 19 {
            let _ = fields.next()?;
            index = index.saturating_add(1);
        }
        fields.next()?.parse::<u64>().ok()
    }
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    {
        // proc_pidinfo/sysctl are not async-signal-safe. Send pid with tick 0
        // and let the supervisor sample the live start tick.
        let _ = pid;
        None
    }
}

#[cfg(unix)]
fn cloak_env_fd(name: &str) -> Result<()> {
    let Ok(fd_str) = std::env::var(name) else {
        return Ok(());
    };
    let fd = fd_str.parse::<i32>().map_err(|_| {
        Error::InvalidArgument(format!("worker channel {name} is not a file descriptor"))
    })?;
    if fd < 0 {
        return Err(Error::InvalidArgument(format!(
            "worker channel {name} is negative"
        )));
    }
    // SAFETY: fcntl F_GETFD on a candidate inherited FD number.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFD) };
    if flags < 0 {
        // AUTH may already be closed after the handshake; IPC must still cloak.
        if name == WORKER_AUTH_FD_ENV {
            return Ok(());
        }
        return Err(Error::Io(io::Error::last_os_error()));
    }
    // SAFETY: F_SETFD with FD_CLOEXEC so grandchildren cannot inherit the channel.
    let rc = unsafe { libc::fcntl(fd, libc::F_SETFD, flags | libc::FD_CLOEXEC) };
    if rc != 0 {
        return Err(Error::Io(io::Error::last_os_error()));
    }
    Ok(())
}

fn write_ipc_fault(message: &str) -> io::Result<()> {
    let Ok(fd_str) = std::env::var(WORKER_IPC_FD_ENV) else {
        // Best-effort stderr for hosts without IPC.
        eprintln!("lovelacer worker fault: {message}");
        return Ok(());
    };
    let Ok(fd) = fd_str.parse::<i32>() else {
        return Ok(());
    };
    if fd < 0 {
        return Ok(());
    }
    #[cfg(unix)]
    {
        use std::os::fd::FromRawFd;
        let Some(probe) = inherited_channel_file(fd) else {
            return Ok(());
        };
        if !unix_file_is_supervisor_channel(&probe) {
            return Ok(());
        }
        drop(probe);
        // SAFETY: FD was provided by the parent supervisor for this worker.
        let mut file = unsafe { std::fs::File::from_raw_fd(fd) };
        let bytes = message.as_bytes();
        let write_len = bytes.len().min(MAX_IPC_FAULT_BYTES);
        let len = u32::try_from(write_len).unwrap_or(0);
        file.write_all(&len.to_le_bytes())?;
        file.write_all(&bytes[..write_len])?;
        file.flush()?;
        // Keep the FD open until process exit (avoids double-close with inherited FDs).
        let _kept_open = std::mem::ManuallyDrop::new(file);
        Ok(())
    }
    #[cfg(not(unix))]
    {
        let _ = fd;
        eprintln!("lovelacer worker fault: {message}");
        Ok(())
    }
}
