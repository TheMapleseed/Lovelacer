//! Checkpoint / rollback registry for named units.

use crate::error::{Error, Result};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

/// Capture a checkpoint blob for a unit.
pub type SnapshotFn = fn() -> std::result::Result<Vec<u8>, String>;

/// Restore a unit from a checkpoint blob.
pub type RestoreFn = fn(&[u8]) -> std::result::Result<(), String>;

/// Snapshot/restore hooks for one unit.
#[derive(Clone)]
pub struct CheckpointHooks {
    /// Unit name.
    pub unit: String,
    /// Produce a checkpoint before / between attempts.
    pub snapshot: SnapshotFn,
    /// Restore from the last good checkpoint on heal.
    pub restore: RestoreFn,
}

/// Construction parameters for [`CheckpointHooks`] (≤2 args including receiver).
pub struct CheckpointHooksParams {
    /// Unit name.
    pub unit: String,
    /// Snapshot callback.
    pub snapshot: SnapshotFn,
    /// Restore callback.
    pub restore: RestoreFn,
}

impl CheckpointHooks {
    /// Create hooks from a parameter struct.
    pub fn new(params: CheckpointHooksParams) -> Self {
        Self {
            unit: params.unit,
            snapshot: params.snapshot,
            restore: params.restore,
        }
    }
}

#[derive(Default)]
struct CheckpointState {
    hooks: HashMap<String, CheckpointHooks>,
    blobs: HashMap<String, Vec<u8>>,
}

fn state() -> &'static Mutex<CheckpointState> {
    static STATE: OnceLock<Mutex<CheckpointState>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(CheckpointState::default()))
}

fn lock_state() -> std::sync::MutexGuard<'static, CheckpointState> {
    state()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Register snapshot/restore hooks for a unit.
pub fn register_checkpoint_hooks(hooks: CheckpointHooks) {
    let name = hooks.unit.clone();
    lock_state().hooks.insert(name, hooks);
}

/// Take and store a checkpoint for `unit`.
pub fn take_checkpoint(unit: &str) -> Result<()> {
    let hooks = {
        let guard = lock_state();
        guard.hooks.get(unit).cloned()
    };
    let Some(hooks) = hooks else {
        return Err(Error::InvalidArgument(format!(
            "no checkpoint hooks for unit '{unit}'"
        )));
    };
    let blob = (hooks.snapshot)().map_err(|message| {
        Error::Internal(format!("reported:checkpoint snapshot failed: {message}"))
    })?;
    // Cap checkpoint size for host safety.
    const MAX_CHECKPOINT_BYTES: usize = 1024 * 1024;
    if blob.len() > MAX_CHECKPOINT_BYTES {
        return Err(Error::InvalidArgument(format!(
            "checkpoint for '{unit}' exceeds {MAX_CHECKPOINT_BYTES} bytes"
        )));
    }
    lock_state().blobs.insert(unit.to_string(), blob);
    Ok(())
}

/// Restore the last checkpoint for `unit`.
pub fn restore_checkpoint(unit: &str) -> Result<()> {
    let (hooks, blob) = {
        let guard = lock_state();
        let hooks = guard.hooks.get(unit).cloned();
        let blob = guard.blobs.get(unit).cloned();
        (hooks, blob)
    };
    let Some(hooks) = hooks else {
        return Err(Error::InvalidArgument(format!(
            "no checkpoint hooks for unit '{unit}'"
        )));
    };
    let Some(blob) = blob else {
        return Err(Error::Internal(
            "reported:checkpoint restore failed: no snapshot available".into(),
        ));
    };
    (hooks.restore)(&blob).map_err(|message| {
        Error::Internal(format!("reported:checkpoint restore failed: {message}"))
    })
}

/// Clear hooks and blobs (tests).
pub fn clear_checkpoints() {
    let mut guard = lock_state();
    guard.hooks.clear();
    guard.blobs.clear();
}
