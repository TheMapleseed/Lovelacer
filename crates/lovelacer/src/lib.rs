//! Lovelacer — Ada-inspired configurable self-healing for Rust and C hosts.
//!
//! Default (no config): isolate each protected unit in a subprocess; on fault,
//! kill the child and restart until the restart budget is exhausted, then abort.

#![forbid(unsafe_op_in_unsafe_fn)]
#![deny(missing_docs)]

mod checkpoint_registry;
mod cleanup;
mod config;
mod constrained;
mod contract_cases;
mod contract_registry;
mod contract_values;
mod controlled;
mod engine;
mod error;
mod fault;
mod fault_history;
mod health;
mod integrity;
mod mode;
mod n_version;
mod protected;
mod quantified;
mod recovery_block;
mod self_heal;
mod strategy;
mod supervised_task;
mod unit;

pub use checkpoint_registry::{
    CheckpointHooks, CheckpointHooksParams, RestoreFn, SnapshotFn, clear_checkpoints,
    register_checkpoint_hooks, restore_checkpoint, take_checkpoint,
};
pub use cleanup::ScopeGuard;
pub use config::{EngineConfig, StrategyKind, TerminalPolicy, load_kdl, load_kdl_str};
pub use constrained::{RangeI64, RangeI64Params, RangeU64, RangeU64Params};
pub use contract_cases::{
    ContractCase, ContractCaseReport, ContractCaseSet, ContractCaseSetParams, MAX_CONTRACT_CASES,
    eval_contract_cases,
};
pub use contract_registry::{
    ContractPredicate, ContractRecovery, UnitContract, clear_contracts, get_contract,
    register_contract,
};
pub use contract_values::{
    MAX_OLD_VALUES, OldI64Params, OldValues, ResultValue, clear_contract_values, get_old_values,
    get_result_value, set_old_values, set_result_value,
};
pub use controlled::{Controlled, ControlledBox};
pub use engine::{Engine, EngineBuilder, RestartWindowParams, RunOutcome, UnitRunResult};
pub use error::{Error, Result};
pub use fault::{Fault, FaultKind};
pub use fault_history::{
    FAULT_HISTORY_CAPACITY, FaultRecord, RecordFaultParams, clear_fault_history, fault_history,
    fault_history_len, record_fault,
};
pub use health::{
    HealthCheck, HealthMonitor, HealthMonitorParams, HealthSweepReport, MAX_HEALTH_MONITORS,
    clear_health_monitors, health_monitor_count, register_health_monitor, run_health_monitors,
};
pub use integrity::{
    IntegrityPolicy, MAX_INTEGRITY_BYTES, clear_integrity_policy, clear_restore_flag, digest_file,
    fnv1a64, get_integrity_policy, last_restore_occurred, prepare_digest, restore_from_known_good,
    set_integrity_policy, verify_artifact,
};
pub use mode::{ModeRequest, SystemMode, current_mode, request_mode, reset_mode};
pub use n_version::{
    MAX_N_VERSIONS, NVersionParams, NVersionPolicy, NVersionReport, NVersionSet, VersionBody,
    run_n_version,
};
pub use protected::{
    EntryCallParams, MAX_ENTRY_WAIT_ITERS, ProtectedObject, ProtectedObjectParams, TimedEntryParams,
};
pub use quantified::{MAX_QUANTIFIED_LEN, QuantifiedParams, exists, for_all};
pub use recovery_block::{
    AcceptanceTest, MAX_RECOVERY_ALTERNATES, RecoveryBlock, RecoveryBlockParams,
    RecoveryBlockReport, RecoveryBody, run_recovery_block,
};
pub use supervised_task::{
    MAX_TASK_RESTARTS, SupervisedTaskParams, SupervisedTaskReport, TaskBody, run_supervised_task,
};
pub use self_heal::{
    ENV_KNOWN_GOOD, ENV_SELF_HEAL_REEXEC, SELF_CONFIG_UNIT, SELF_IMAGE_UNIT, SelfHealConfig,
    SelfHealReport, image_was_restored, run_self_heal,
};
pub use strategy::{
    BinaryIntegrity, CheckpointRollback, ContractsRecovery, FaultEvent, HealContext, HealStrategy,
    StrategyOutcome, StrategyRegistry, SubprocessSupervisor,
};
pub use unit::{
    CUnitFn, CUnitRegistration, RegisteredUnit, RustUnitRegistration, UnitFn, UnitId, UnitRegistry,
    discover_units, register_c_unit, register_unit, try_run_as_worker,
};

#[cfg(feature = "macros")]
pub use lovelacer_macros::unit;

/// Re-export for `#[lovelacer::unit]` inventory submissions.
#[doc(hidden)]
pub use inventory;

/// Environment variable that marks a process as a Lovelacer worker child.
pub const WORKER_ENV: &str = "LOVELACER_WORKER";

/// Environment variable for the optional worker IPC write FD (Unix).
pub const WORKER_IPC_FD_ENV: &str = "LOVELACER_IPC_FD";
