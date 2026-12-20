//! C ABI for Lovelacer.
//!
//! # Host startup order
//!
//! 1. Register every unit (`lovelacer_register_unit`).
//! 2. Call `lovelacer_maybe_run_worker` (exits if this process is a child).
//! 3. Create an engine (`lovelacer_engine_new` / `lovelacer_engine_from_kdl`).
//! 4. Run units with `lovelacer_run_unit`.

#![allow(clippy::missing_safety_doc)]
#![cfg_attr(test, allow(missing_docs))]

use lovelacer::{
    CUnitRegistration, Engine, EngineConfig, ModeRequest, SelfCheckConfig, SelfHealConfig,
    StrategyKind, SystemMode, TerminalPolicy, current_mode, image_was_restored, register_c_unit,
    request_mode, reset_mode, run_self_checks, run_self_heal, try_run_as_worker,
};
use std::ffi::{CStr, c_char, c_int, c_void};
use std::path::PathBuf;
use std::ptr;
use std::time::Duration;

/// Success.
pub const LOVELACER_OK: c_int = 0;
/// Generic failure / invalid argument.
pub const LOVELACER_ERR: c_int = 1;
/// Unknown unit.
pub const LOVELACER_ERR_UNKNOWN_UNIT: c_int = 2;
/// Restart budget exhausted (terminal return_error).
pub const LOVELACER_ERR_BUDGET: c_int = 3;
/// Strategy unavailable / stub.
pub const LOVELACER_ERR_STRATEGY: c_int = 4;
/// Configuration error.
pub const LOVELACER_ERR_CONFIG: c_int = 5;
/// Unit degraded (terminal degrade) — not a hard failure.
pub const LOVELACER_DEGRADED: c_int = 10;

/// Strategy: subprocess supervisor (default).
pub const LOVELACER_STRATEGY_SUBPROCESS: c_int = 0;
/// Strategy: contracts recovery.
pub const LOVELACER_STRATEGY_CONTRACTS: c_int = 1;
/// Strategy: checkpoint rollback.
pub const LOVELACER_STRATEGY_CHECKPOINT: c_int = 2;
/// Strategy: binary integrity.
pub const LOVELACER_STRATEGY_INTEGRITY: c_int = 3;

/// Terminal: abort process (default).
pub const LOVELACER_TERMINAL_ABORT: c_int = 0;
/// Terminal: return error to caller.
pub const LOVELACER_TERMINAL_RETURN_ERROR: c_int = 1;
/// Terminal: degrade unit and continue.
pub const LOVELACER_TERMINAL_DEGRADE: c_int = 2;

/// System mode: nominal.
pub const LOVELACER_MODE_NOMINAL: c_int = 0;
/// System mode: degraded.
pub const LOVELACER_MODE_DEGRADED: c_int = 1;
/// System mode: safe.
pub const LOVELACER_MODE_SAFE: c_int = 2;

/// C configuration mirror of [`EngineConfig`].
#[repr(C)]
pub struct LovelacerConfig {
    /// One of `LOVELACER_STRATEGY_*`.
    pub strategy: c_int,
    /// Restart budget (default 3).
    pub restart_budget: u32,
    /// One of `LOVELACER_TERMINAL_*`.
    pub terminal: c_int,
    /// Backoff between restarts in milliseconds.
    pub backoff_ms: u32,
    /// Non-zero to run the subprocess strategy in-process.
    pub in_process: c_int,
    /// Hang timeout in milliseconds; `0` disables hang kill.
    pub hang_timeout_ms: u32,
    /// SIGTERM→SIGKILL grace after hang, in milliseconds.
    pub kill_grace_ms: u32,
    /// Absolute path roots (`null` / empty ⇒ unrestricted for engine_new).
    pub allowed_path_roots: *const *const c_char,
}

impl Default for LovelacerConfig {
    fn default() -> Self {
        Self {
            strategy: LOVELACER_STRATEGY_SUBPROCESS,
            restart_budget: 3,
            terminal: LOVELACER_TERMINAL_ABORT,
            backoff_ms: 50,
            in_process: 0,
            hang_timeout_ms: 0,
            kill_grace_ms: 200,
            allowed_path_roots: ptr::null(),
        }
    }
}

fn strategy_from_c(v: c_int) -> Option<StrategyKind> {
    match v {
        LOVELACER_STRATEGY_SUBPROCESS => Some(StrategyKind::SubprocessSupervisor),
        LOVELACER_STRATEGY_CONTRACTS => Some(StrategyKind::ContractsRecovery),
        LOVELACER_STRATEGY_CHECKPOINT => Some(StrategyKind::CheckpointRollback),
        LOVELACER_STRATEGY_INTEGRITY => Some(StrategyKind::BinaryIntegrity),
        _ => None,
    }
}

fn terminal_from_c(v: c_int) -> Option<TerminalPolicy> {
    match v {
        LOVELACER_TERMINAL_ABORT => Some(TerminalPolicy::AbortProcess),
        LOVELACER_TERMINAL_RETURN_ERROR => Some(TerminalPolicy::ReturnError),
        LOVELACER_TERMINAL_DEGRADE => Some(TerminalPolicy::Degrade),
        _ => None,
    }
}

fn config_from_c(c: &LovelacerConfig) -> Result<EngineConfig, c_int> {
    // Engine config: null roots stay unrestricted (trusted C host).
    let allowed_path_roots = c_path_root_list(c.allowed_path_roots)?.unwrap_or_default();
    let allow_unrestricted_paths = allowed_path_roots.is_empty();
    Ok(EngineConfig {
        strategy: strategy_from_c(c.strategy).ok_or(LOVELACER_ERR)?,
        restart_budget: c.restart_budget,
        terminal: terminal_from_c(c.terminal).ok_or(LOVELACER_ERR)?,
        backoff: Duration::from_millis(u64::from(c.backoff_ms)),
        in_process: c.in_process != 0,
        restart_window: Duration::ZERO,
        restart_window_max: 0,
        worker_exe: None,
        hang_timeout: Duration::from_millis(u64::from(c.hang_timeout_ms)),
        kill_grace: Duration::from_millis(u64::from(c.kill_grace_ms)),
        allowed_path_roots,
        allow_unrestricted_paths,
        self_heal_known_good: None,
        self_heal_artifact: None,
        self_heal_config: None,
        self_heal_reexec: true,
    })
}

/// Bound on C-supplied path-root list length (Power of 10 Rule 2).
const MAX_C_PATH_ROOTS: usize = 64;

/// Parse a NULL-terminated C array of absolute path roots.
///
/// Returns `None` when `roots` is null (caller chooses a default). Returns
/// `Some(vec)` for an explicit list, including empty (`{ NULL }`) which means
/// unrestricted trusted-host mode.
///
/// # Safety
///
/// `roots` must be null or point to a NULL-terminated list of valid C strings.
fn c_path_root_list(roots: *const *const c_char) -> Result<Option<Vec<PathBuf>>, c_int> {
    if roots.is_null() {
        return Ok(None);
    }
    let mut out = Vec::new();
    let mut index = 0usize;
    while index < MAX_C_PATH_ROOTS {
        // SAFETY: roots is a caller-provided NULL-terminated pointer array.
        let entry = unsafe { *roots.add(index) };
        if entry.is_null() {
            break;
        }
        // SAFETY: entry is a NUL-terminated C string from the caller list.
        let cstr = unsafe { CStr::from_ptr(entry) };
        let Ok(path) = cstr.to_str() else {
            return Err(LOVELACER_ERR);
        };
        if path.is_empty() || path.len() > 4096 || !std::path::Path::new(path).is_absolute() {
            return Err(LOVELACER_ERR);
        }
        out.push(PathBuf::from(path));
        index = index.saturating_add(1);
    }
    if index >= MAX_C_PATH_ROOTS {
        // SAFETY: check whether the list was truncated without a terminator.
        let entry = unsafe { *roots.add(MAX_C_PATH_ROOTS) };
        if !entry.is_null() {
            return Err(LOVELACER_ERR);
        }
    }
    Ok(Some(out))
}

fn self_heal_roots_from_c(roots: *const *const c_char) -> Result<Vec<PathBuf>, c_int> {
    match c_path_root_list(roots)? {
        // NULL => confine to current executable parent (safe default).
        None => lovelacer::default_self_heal_path_roots().map_err(|_| LOVELACER_ERR),
        // Explicit list, including empty `{ NULL }` => unrestricted trusted host.
        Some(list) => Ok(list),
    }
}

fn map_error(err: lovelacer::Error) -> c_int {
    match err {
        lovelacer::Error::UnknownUnit(_) => LOVELACER_ERR_UNKNOWN_UNIT,
        lovelacer::Error::BudgetExhausted { .. } => LOVELACER_ERR_BUDGET,
        lovelacer::Error::StrategyUnavailable(_) => LOVELACER_ERR_STRATEGY,
        lovelacer::Error::Config(_) => LOVELACER_ERR_CONFIG,
        _ => LOVELACER_ERR,
    }
}

/// Fill `out` with default configuration.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lovelacer_config_default(out: *mut LovelacerConfig) {
    if out.is_null() {
        return;
    }
    // SAFETY: caller provided a valid LovelacerConfig pointer.
    unsafe {
        ptr::write(out, LovelacerConfig::default());
    }
}

/// Register a C unit. Must be called in both the supervisor and (via main
/// re-entry) the worker process before [`lovelacer_maybe_run_worker`].
///
/// Returns `LOVELACER_OK` or `LOVELACER_ERR`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lovelacer_register_unit(
    name: *const c_char,
    entry: Option<unsafe extern "C" fn(*mut c_void) -> c_int>,
    userdata: *mut c_void,
) -> c_int {
    if name.is_null() {
        return LOVELACER_ERR;
    }
    let Some(entry) = entry else {
        return LOVELACER_ERR;
    };
    // SAFETY: name is a caller-provided NUL-terminated C string.
    let cstr = unsafe { CStr::from_ptr(name) };
    let Ok(name) = cstr.to_str() else {
        return LOVELACER_ERR;
    };
    if name.is_empty() || name.len() > 256 {
        return LOVELACER_ERR;
    }
    // SAFETY: userdata validity is the caller's contract for all invocations.
    unsafe {
        register_c_unit(CUnitRegistration {
            name: name.to_string(),
            entry,
            userdata,
        });
    }
    LOVELACER_OK
}

/// If this process is a Lovelacer worker, run the unit and exit.
///
/// Returns `0` when this process is the supervisor (caller continues).
/// Does not return when acting as a worker.
#[unsafe(no_mangle)]
pub extern "C" fn lovelacer_maybe_run_worker() -> c_int {
    if try_run_as_worker() {
        // Unreachable: try_run_as_worker exits.
        return LOVELACER_OK;
    }
    LOVELACER_OK
}

struct EngineHandle {
    engine: Engine,
}

/// Create an engine from a C config struct. Returns null on error.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lovelacer_engine_new(config: *const LovelacerConfig) -> *mut c_void {
    let cfg = if config.is_null() {
        EngineConfig::default()
    } else {
        // SAFETY: non-null pointer to a LovelacerConfig.
        let c = unsafe { &*config };
        match config_from_c(c) {
            Ok(cfg) => cfg,
            Err(_) => return ptr::null_mut(),
        }
    };
    match Engine::from_config(cfg) {
        Ok(engine) => {
            let handle = Box::new(EngineHandle { engine });
            Box::into_raw(handle) as *mut c_void
        }
        Err(_) => ptr::null_mut(),
    }
}

/// Create an engine from a KDL file path. Returns null on error.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lovelacer_engine_from_kdl(path: *const c_char) -> *mut c_void {
    if path.is_null() {
        return ptr::null_mut();
    }
    // SAFETY: NUL-terminated path string.
    let cstr = unsafe { CStr::from_ptr(path) };
    let Ok(path) = cstr.to_str() else {
        return ptr::null_mut();
    };
    match Engine::from_kdl_path(path, false) {
        Ok(engine) => Box::into_raw(Box::new(EngineHandle { engine })) as *mut c_void,
        Err(_) => ptr::null_mut(),
    }
}

/// Destroy an engine handle.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lovelacer_engine_free(engine: *mut c_void) {
    if engine.is_null() {
        return;
    }
    // SAFETY: engine was produced by lovelacer_engine_new/from_kdl.
    unsafe {
        drop(Box::from_raw(engine as *mut EngineHandle));
    }
}

/// Run a registered unit. `restarts_out` may be null.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lovelacer_run_unit(
    engine: *mut c_void,
    name: *const c_char,
    restarts_out: *mut u32,
) -> c_int {
    if engine.is_null() || name.is_null() {
        return LOVELACER_ERR;
    }
    // SAFETY: `engine` was produced by `lovelacer_engine_new` / `from_kdl`.
    let handle = unsafe { &*(engine as *mut EngineHandle) };
    // SAFETY: `name` is a caller-provided NUL-terminated C string.
    let cstr = unsafe { CStr::from_ptr(name) };
    let Ok(name) = cstr.to_str() else {
        return LOVELACER_ERR;
    };

    match handle.engine.run_unit(name) {
        Ok(lovelacer::RunOutcome::Success { restarts }) => {
            if !restarts_out.is_null() {
                // SAFETY: optional out-parameter provided by caller.
                unsafe {
                    *restarts_out = restarts;
                }
            }
            LOVELACER_OK
        }
        Ok(lovelacer::RunOutcome::Degraded { restarts, .. }) => {
            if !restarts_out.is_null() {
                // SAFETY: optional out-parameter provided by caller.
                unsafe {
                    *restarts_out = restarts;
                }
            }
            LOVELACER_DEGRADED
        }
        Err(err) => map_error(err),
    }
}

/// C parameters for [`lovelacer_self_heal_ex`].
#[repr(C)]
pub struct LovelacerSelfHealParams {
    /// Required known-good image path.
    pub known_good_path: *const c_char,
    /// Optional artifact path (null → current executable).
    pub artifact_path: *const c_char,
    /// Optional config path.
    pub config_path: *const c_char,
    /// Non-zero to re-exec after image restore.
    pub reexec: c_int,
    /// Restart budget; `0` means default `3`.
    pub restart_budget: u32,
    /// Absolute path roots: `null` ⇒ current-exe parent; empty `{ NULL }` ⇒ unrestricted.
    pub allowed_path_roots: *const *const c_char,
}

/// C parameters for [`lovelacer_self_check`].
#[repr(C)]
pub struct LovelacerSelfCheckParams {
    /// Required known-good path.
    pub known_good_path: *const c_char,
    /// Optional artifact path.
    pub artifact_path: *const c_char,
    /// Optional config path.
    pub config_path: *const c_char,
    /// Non-zero to require Nominal mode.
    pub require_nominal: c_int,
}

/// Compact self-check report for C hosts.
#[repr(C)]
pub struct LovelacerSelfCheckReport {
    /// Non-zero when every finding passed.
    pub all_ok: c_int,
    /// Known-good path present.
    pub known_good_ok: c_int,
    /// Image digest match.
    pub image_ok: c_int,
    /// Config digest match (or skipped).
    pub config_ok: c_int,
    /// Mode check.
    pub mode_ok: c_int,
}

fn optional_c_path(ptr: *const c_char) -> Result<Option<PathBuf>, c_int> {
    if ptr.is_null() {
        return Ok(None);
    }
    // SAFETY: caller-provided optional NUL-terminated path.
    let cstr = unsafe { CStr::from_ptr(ptr) };
    let Ok(path) = cstr.to_str() else {
        return Err(LOVELACER_ERR);
    };
    if path.is_empty() || path.len() > 4096 {
        return Err(LOVELACER_ERR);
    }
    Ok(Some(PathBuf::from(path)))
}

fn required_c_path(ptr: *const c_char) -> Result<PathBuf, c_int> {
    match optional_c_path(ptr)? {
        Some(path) => Ok(path),
        None => Err(LOVELACER_ERR),
    }
}

/// Run Lovelacer self-heal against `known_good_path`.
///
/// When `reexec` is non-zero and the image is restored, the process may be
/// replaced and this call will not return.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lovelacer_self_heal(
    known_good_path: *const c_char,
    reexec: c_int,
) -> c_int {
    let params = LovelacerSelfHealParams {
        known_good_path,
        artifact_path: ptr::null(),
        config_path: ptr::null(),
        reexec,
        restart_budget: 3,
        allowed_path_roots: ptr::null(),
    };
    // SAFETY: stack params with caller path pointer.
    unsafe { lovelacer_self_heal_ex(&params) }
}

/// Extended self-heal with optional artifact/config paths.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lovelacer_self_heal_ex(params: *const LovelacerSelfHealParams) -> c_int {
    if params.is_null() {
        return LOVELACER_ERR;
    }
    lovelacer::cache_running_image_digest();
    // SAFETY: caller-provided params struct.
    let params = unsafe { &*params };
    let known_good = match required_c_path(params.known_good_path) {
        Ok(path) => path,
        Err(code) => return code,
    };
    let artifact_path = match optional_c_path(params.artifact_path) {
        Ok(path) => path,
        Err(code) => return code,
    };
    let config_path = match optional_c_path(params.config_path) {
        Ok(path) => path,
        Err(code) => return code,
    };
    let budget = if params.restart_budget == 0 {
        3
    } else {
        params.restart_budget
    };
    let allowed_path_roots = match self_heal_roots_from_c(params.allowed_path_roots) {
        Ok(roots) => roots,
        Err(code) => return code,
    };
    match run_self_heal(SelfHealConfig {
        known_good_path: known_good,
        artifact_path,
        expected_digest: None,
        config_path,
        expected_config_digest: None,
        reexec_after_image_restore: params.reexec != 0,
        restart_budget: budget,
        allowed_path_roots,
    }) {
        Ok(_) => LOVELACER_OK,
        Err(err) => map_error(err),
    }
}

/// Run healer self-checks; writes a compact report when `out` is non-null.
///
/// # Safety
///
/// `params` and optional `out` must be valid pointers from the caller.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn lovelacer_self_check(
    params: *const LovelacerSelfCheckParams,
    out: *mut LovelacerSelfCheckReport,
) -> c_int {
    if params.is_null() {
        return LOVELACER_ERR;
    }
    // SAFETY: caller-provided params.
    let params = unsafe { &*params };
    let known_good = match required_c_path(params.known_good_path) {
        Ok(path) => path,
        Err(code) => return code,
    };
    let artifact = match optional_c_path(params.artifact_path) {
        Ok(path) => path,
        Err(code) => return code,
    };
    let config = match optional_c_path(params.config_path) {
        Ok(path) => path,
        Err(code) => return code,
    };
    match run_self_checks(SelfCheckConfig {
        known_good_path: known_good,
        artifact_path: artifact,
        expected_digest: None,
        config_path: config,
        expected_config_digest: None,
        require_nominal_mode: params.require_nominal != 0,
    }) {
        Ok(report) => {
            if !out.is_null() {
                let finding = |id: &str| {
                    report
                        .findings
                        .iter()
                        .find(|f| f.id == id)
                        .map(|f| if f.ok { 1 } else { 0 })
                        .unwrap_or(1)
                };
                // SAFETY: caller-provided report pointer.
                unsafe {
                    ptr::write(
                        out,
                        LovelacerSelfCheckReport {
                            all_ok: i32::from(report.all_ok),
                            known_good_ok: finding("known_good_present"),
                            image_ok: finding("self_image"),
                            config_ok: finding("self_config"),
                            mode_ok: finding("system_mode"),
                        },
                    );
                }
            }
            if report.all_ok {
                LOVELACER_OK
            } else {
                LOVELACER_ERR
            }
        }
        Err(err) => map_error(err),
    }
}

/// Current system mode (`LOVELACER_MODE_*`).
#[unsafe(no_mangle)]
pub extern "C" fn lovelacer_current_mode() -> c_int {
    match current_mode() {
        SystemMode::Nominal => LOVELACER_MODE_NOMINAL,
        SystemMode::Degraded => LOVELACER_MODE_DEGRADED,
        SystemMode::Safe => LOVELACER_MODE_SAFE,
    }
}

fn mode_from_c(v: c_int) -> Option<SystemMode> {
    match v {
        LOVELACER_MODE_NOMINAL => Some(SystemMode::Nominal),
        LOVELACER_MODE_DEGRADED => Some(SystemMode::Degraded),
        LOVELACER_MODE_SAFE => Some(SystemMode::Safe),
        _ => None,
    }
}

/// Request a mode transition (`LOVELACER_MODE_*`).
///
/// Non-zero `allow_upgrade` permits Safe/Degraded → Nominal upgrades.
#[unsafe(no_mangle)]
pub extern "C" fn lovelacer_request_mode(mode: c_int, allow_upgrade: c_int) -> c_int {
    let Some(mode) = mode_from_c(mode) else {
        return LOVELACER_ERR;
    };
    match request_mode(ModeRequest {
        mode,
        allow_upgrade: allow_upgrade != 0,
    }) {
        Ok(_) => LOVELACER_OK,
        Err(_) => LOVELACER_ERR,
    }
}

/// Confirmation constant for [`lovelacer_reset_mode`] (`'LMRS'`).
pub const LOVELACER_MODE_RESET_CONFIRM: c_int = 0x4c_4d_52_53;

/// Reset system mode to Nominal when `confirm == LOVELACER_MODE_RESET_CONFIRM`.
#[unsafe(no_mangle)]
pub extern "C" fn lovelacer_reset_mode(confirm: c_int) {
    if confirm != LOVELACER_MODE_RESET_CONFIRM {
        return;
    }
    let _ = reset_mode(confirm);
}

/// Non-zero when the last self-heal restore rewrote the image.
#[unsafe(no_mangle)]
pub extern "C" fn lovelacer_image_was_restored() -> c_int {
    i32::from(image_was_restored())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::CString;
    use std::sync::atomic::{AtomicI32, Ordering};

    static CALLS: AtomicI32 = AtomicI32::new(0);

    unsafe extern "C" fn ok_unit(_userdata: *mut c_void) -> c_int {
        CALLS.fetch_add(1, Ordering::SeqCst);
        0
    }

    #[test]
    fn ffi_register_and_run_in_process() {
        CALLS.store(0, Ordering::SeqCst);
        let name = CString::new("ffi_ok").unwrap();
        // SAFETY: static callback; null userdata is unused by ok_unit.
        let rc = unsafe { lovelacer_register_unit(name.as_ptr(), Some(ok_unit), ptr::null_mut()) };
        assert_eq!(rc, LOVELACER_OK);

        let cfg = LovelacerConfig {
            terminal: LOVELACER_TERMINAL_RETURN_ERROR,
            in_process: 1,
            ..LovelacerConfig::default()
        };
        // SAFETY: cfg is a valid local.
        let engine = unsafe { lovelacer_engine_new(&cfg) };
        assert!(!engine.is_null());

        let mut restarts = 0u32;
        // SAFETY: engine from lovelacer_engine_new; name is live CString.
        let rc = unsafe { lovelacer_run_unit(engine, name.as_ptr(), &mut restarts) };
        assert_eq!(rc, LOVELACER_OK);
        assert_eq!(restarts, 0);
        assert!(CALLS.load(Ordering::SeqCst) >= 1);

        // SAFETY: matching free for engine_new.
        unsafe { lovelacer_engine_free(engine) };
    }

    #[test]
    fn ffi_unknown_unit_errors() {
        let cfg = LovelacerConfig {
            terminal: LOVELACER_TERMINAL_RETURN_ERROR,
            in_process: 1,
            ..LovelacerConfig::default()
        };
        // SAFETY: cfg is a valid local.
        let engine = unsafe { lovelacer_engine_new(&cfg) };
        let name = CString::new("no_such_ffi_unit").unwrap();
        // SAFETY: engine from engine_new; name is live.
        let rc = unsafe { lovelacer_run_unit(engine, name.as_ptr(), ptr::null_mut()) };
        assert_eq!(rc, LOVELACER_ERR_UNKNOWN_UNIT);
        // SAFETY: matching free.
        unsafe { lovelacer_engine_free(engine) };
    }

    #[test]
    fn ffi_mode_and_restore_flag() {
        lovelacer_reset_mode(LOVELACER_MODE_RESET_CONFIRM);
        assert_eq!(lovelacer_current_mode(), LOVELACER_MODE_NOMINAL);
        assert_eq!(lovelacer_request_mode(LOVELACER_MODE_SAFE, 0), LOVELACER_OK);
        assert_eq!(lovelacer_current_mode(), LOVELACER_MODE_SAFE);
        assert_eq!(
            lovelacer_request_mode(LOVELACER_MODE_NOMINAL, 0),
            LOVELACER_ERR
        );
        assert_eq!(
            lovelacer_request_mode(LOVELACER_MODE_NOMINAL, 1),
            LOVELACER_OK
        );
        assert_eq!(lovelacer_current_mode(), LOVELACER_MODE_NOMINAL);
        let _ = lovelacer_image_was_restored();
        lovelacer_reset_mode(0); // ignored without confirm
        lovelacer_reset_mode(LOVELACER_MODE_RESET_CONFIRM);
    }
}
