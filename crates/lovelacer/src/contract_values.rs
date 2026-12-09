//! ``'Old`` / ``'Result`` style contract values (Ada featureset A6).

use crate::error::{Error, Result};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

/// Maximum simultaneous old-value slots.
pub const MAX_OLD_VALUES: usize = 64;

/// Parameters for [`OldValues::set_i64`].
#[derive(Debug, Clone)]
pub struct OldI64Params {
    /// Slot name.
    pub name: String,
    /// Captured value.
    pub value: i64,
}

/// Snapshot of values captured before a unit runs (Ada ``'Old``).
#[derive(Debug, Clone, Default)]
pub struct OldValues {
    ints: HashMap<String, i64>,
}

impl OldValues {
    /// Empty snapshot.
    pub fn new() -> Self {
        Self::default()
    }

    /// Store an integer under `params.name`.
    pub fn set_i64(&mut self, params: OldI64Params) -> Result<()> {
        if self.ints.len() >= MAX_OLD_VALUES && !self.ints.contains_key(&params.name) {
            return Err(Error::InvalidArgument(format!(
                "at most {MAX_OLD_VALUES} old values"
            )));
        }
        self.ints.insert(params.name, params.value);
        Ok(())
    }

    /// Fetch a previously stored integer.
    pub fn get_i64(&self, name: &str) -> Option<i64> {
        self.ints.get(name).copied()
    }
}

/// Result value published after a unit body (Ada ``'Result`` for scalar results).
#[derive(Debug, Clone, Default)]
pub struct ResultValue {
    int: Option<i64>,
}

impl ResultValue {
    /// Empty result.
    pub fn new() -> Self {
        Self::default()
    }

    /// Publish an integer result.
    pub fn set_i64(&mut self, value: i64) {
        self.int = Some(value);
    }

    /// Read the published integer result.
    pub fn get_i64(&self) -> Option<i64> {
        self.int
    }
}

#[derive(Default)]
struct ValueState {
    old: HashMap<String, OldValues>,
    result: HashMap<String, ResultValue>,
}

fn values() -> &'static Mutex<ValueState> {
    static STATE: OnceLock<Mutex<ValueState>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(ValueState::default()))
}

fn lock_values() -> std::sync::MutexGuard<'static, ValueState> {
    values()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Store ``'Old`` snapshot for `unit`.
pub fn set_old_values(unit: &str, old: OldValues) {
    lock_values().old.insert(unit.to_string(), old);
}

/// Fetch ``'Old`` snapshot for `unit`.
pub fn get_old_values(unit: &str) -> Option<OldValues> {
    lock_values().old.get(unit).cloned()
}

/// Store ``'Result`` for `unit`.
pub fn set_result_value(unit: &str, result: ResultValue) {
    lock_values().result.insert(unit.to_string(), result);
}

/// Fetch ``'Result`` for `unit`.
pub fn get_result_value(unit: &str) -> Option<ResultValue> {
    lock_values().result.get(unit).cloned()
}

/// Clear all contract value slots (tests).
pub fn clear_contract_values() {
    let mut state = lock_values();
    state.old.clear();
    state.result.clear();
}
