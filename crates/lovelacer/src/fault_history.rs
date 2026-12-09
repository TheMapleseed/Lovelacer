//! Fault history / telemetry ring buffer (Ada featureset D8).

use crate::fault::{Fault, FaultKind};
use std::collections::VecDeque;
use std::sync::{Mutex, OnceLock};

/// Maximum retained fault records (Power of 10 bounded storage).
pub const FAULT_HISTORY_CAPACITY: usize = 64;

/// One telemetry record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FaultRecord {
    /// Monotonic sequence number (starts at 1).
    pub sequence: u64,
    /// Unit or subsystem name.
    pub unit: String,
    /// Fault classification.
    pub kind: FaultKind,
    /// Detail message (copied from [`Fault::message`]).
    pub message: String,
}

/// Parameters for [`record_fault`].
pub struct RecordFaultParams<'a> {
    /// Unit or subsystem name.
    pub unit: &'a str,
    /// Fault to record.
    pub fault: &'a Fault,
}

struct HistoryState {
    next_sequence: u64,
    records: VecDeque<FaultRecord>,
}

impl Default for HistoryState {
    fn default() -> Self {
        Self {
            next_sequence: 1,
            records: VecDeque::with_capacity(FAULT_HISTORY_CAPACITY),
        }
    }
}

fn history() -> &'static Mutex<HistoryState> {
    static HISTORY: OnceLock<Mutex<HistoryState>> = OnceLock::new();
    HISTORY.get_or_init(|| Mutex::new(HistoryState::default()))
}

fn lock_history() -> std::sync::MutexGuard<'static, HistoryState> {
    history()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Append a fault to the ring buffer (drops oldest when full).
pub fn record_fault(params: RecordFaultParams<'_>) {
    let mut state = lock_history();
    let sequence = state.next_sequence;
    state.next_sequence = state.next_sequence.saturating_add(1);
    if state.records.len() >= FAULT_HISTORY_CAPACITY {
        state.records.pop_front();
    }
    state.records.push_back(FaultRecord {
        sequence,
        unit: params.unit.to_string(),
        kind: params.fault.kind,
        message: params.fault.message.clone(),
    });
}

/// Snapshot of retained records (oldest → newest).
pub fn fault_history() -> Vec<FaultRecord> {
    lock_history().records.iter().cloned().collect()
}

/// Number of retained records.
pub fn fault_history_len() -> usize {
    lock_history().records.len()
}

/// Clear history (tests / mission reset).
pub fn clear_fault_history() {
    let mut state = lock_history();
    state.records.clear();
    state.next_sequence = 1;
}
