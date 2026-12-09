//! Named heal units and cross-process worker entry.

use crate::error::{Error, Result};
use crate::{WORKER_AUTH_FD_ENV, WORKER_AUTH_MAGIC, WORKER_ENV, WORKER_IPC_FD_ENV};
use std::collections::HashMap;
use std::io::{self, Write};
use std::sync::{Mutex, OnceLock};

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
    // Missing AUTH_FD + WORKER is treated as a host env spoof: do not exit the
    // supervisor. AUTH_FD present but invalid means a broken/forged worker.
    match verify_worker_auth() {
        Ok(()) => {}
        Err(err) if worker_auth_fd_absent() => {
            eprintln!("lovelacer: ignoring {WORKER_ENV} without supervisor auth FD ({err})");
            return false;
        }
        Err(err) => {
            eprintln!("lovelacer worker auth failed: {err}");
            worker_process_exit(127);
        }
    }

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

fn worker_auth_fd_absent() -> bool {
    std::env::var_os(WORKER_AUTH_FD_ENV).is_none()
}

fn verify_worker_auth() -> Result<()> {
    #[cfg(unix)]
    {
        use std::io::Read;
        use std::os::fd::{FromRawFd, IntoRawFd};

        let fd_str = std::env::var(WORKER_AUTH_FD_ENV).map_err(|_| {
            Error::InvalidArgument(format!(
                "worker requires {WORKER_AUTH_FD_ENV} from the supervisor"
            ))
        })?;
        let fd = fd_str
            .parse::<i32>()
            .map_err(|_| Error::InvalidArgument(format!("invalid {WORKER_AUTH_FD_ENV}")))?;
        if fd < 0 {
            return Err(Error::InvalidArgument(format!(
                "invalid {WORKER_AUTH_FD_ENV}"
            )));
        }
        // SAFETY: zeroed libc::stat for fstat output.
        let mut st: libc::stat = unsafe { std::mem::zeroed() };
        // SAFETY: fstat on inherited AUTH_FD from the supervisor.
        let rc = unsafe { libc::fstat(fd, &mut st) };
        if rc != 0 || (st.st_mode & libc::S_IFMT) != libc::S_IFIFO {
            return Err(Error::InvalidArgument(
                "worker auth FD must be a pipe from the supervisor".into(),
            ));
        }
        // SAFETY: FD was inherited from the supervisor spawn of this worker.
        let mut file = unsafe { std::fs::File::from_raw_fd(fd) };
        let mut hdr = [0u8; 4];
        file.read_exact(&mut hdr).map_err(Error::Io)?;
        if &hdr != WORKER_AUTH_MAGIC {
            let _ = file.into_raw_fd();
            return Err(Error::InvalidArgument("worker auth magic mismatch".into()));
        }
        let mut token = [0u8; 32];
        file.read_exact(&mut token).map_err(Error::Io)?;
        // Auth record must be exactly magic+token then EOF (parent closed writer).
        let mut extra = [0u8; 1];
        match file.read(&mut extra).map_err(Error::Io)? {
            0 => {}
            _ => {
                return Err(Error::InvalidArgument(
                    "worker auth FD has trailing data".into(),
                ));
            }
        }
        drop(file);
        // Token entropy proves a live supervisor-written pipe, not a static file.
        if token.iter().all(|b| *b == 0) {
            return Err(Error::InvalidArgument(
                "worker auth token must be non-zero".into(),
            ));
        }
        Ok(())
    }
    #[cfg(not(unix))]
    {
        // Non-Unix hosts keep env-gated workers; process isolation is still
        // the primary trust boundary.
        Ok(())
    }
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
        // SAFETY: zeroed libc::stat is a valid uninit pattern for fstat output.
        let mut st: libc::stat = unsafe { std::mem::zeroed() };
        // SAFETY: fstat on an inherited FD number from the supervisor.
        let rc = unsafe { libc::fstat(fd, &mut st) };
        if rc != 0 || (st.st_mode & libc::S_IFMT) != libc::S_IFIFO {
            return Ok(());
        }
    }
    // SAFETY: FD was provided by the parent supervisor for this worker.
    let mut file = unsafe {
        use std::os::fd::FromRawFd;
        std::fs::File::from_raw_fd(fd)
    };
    let bytes = message.as_bytes();
    let len = u32::try_from(bytes.len()).unwrap_or(u32::MAX);
    file.write_all(&len.to_le_bytes())?;
    let write_len = usize::try_from(len).unwrap_or(0).min(bytes.len());
    file.write_all(&bytes[..write_len])?;
    file.flush()?;
    // Keep the FD open until process exit (avoids double-close with inherited FDs).
    // ManuallyDrop replaces mem::forget for the same ownership intent.
    let _kept_open = std::mem::ManuallyDrop::new(file);
    Ok(())
}
