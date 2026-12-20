//! Lovelacer — Ada-inspired configurable self-healing for Rust and C hosts.
//!
//! Default (no config): isolate each protected unit in a subprocess; on fault,
//! kill the child and restart until the restart budget is exhausted, then abort.

#![forbid(unsafe_op_in_unsafe_fn)]
#![deny(missing_docs)]

mod atc;
mod checkpoint_registry;
mod class_contracts;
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
mod paths;
mod pool;
mod protected;
mod quantified;
mod ravenscar;
mod recovery_block;
mod self_check;
mod self_heal;
pub(crate) mod strategy;
mod supervised_task;
mod unit;

pub use atc::{AbortToken, AbortTokenParams, AtcRunParams, AtcRunReport, run_until_abort_or_done};
pub use checkpoint_registry::{
    CheckpointHooks, CheckpointHooksParams, RestoreFn, SnapshotFn, clear_checkpoints,
    register_checkpoint_hooks, restore_checkpoint, take_checkpoint,
};
pub use class_contracts::{
    ClassContract, ClassContractParams, ClassContractPhase, ClassPredicate, MAX_CLASS_CONTRACTS,
    MAX_CLASS_MEMBERS, bind_unit_to_class, classes_for_unit, clear_class_contracts,
    eval_class_contracts, get_class_contract, register_class_contract,
};
pub use cleanup::ScopeGuard;
pub use config::{
    EngineConfig, StrategyKind, TerminalPolicy, load_kdl, load_kdl_str, normalize_path_policy,
};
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
    IntegrityDigest, IntegrityPolicy, MAX_INTEGRITY_BYTES, cache_running_image_digest,
    clear_integrity_policy, clear_restore_flag, digest_file, fnv1a64, get_integrity_policy,
    last_restore_occurred, prepare_digest, restore_from_known_good, set_integrity_policy,
    verify_artifact,
};
pub use mode::{
    MODE_RESET_CONFIRM, ModeRequest, SystemMode, current_mode, request_mode, reset_mode,
};
pub use n_version::{
    MAX_N_VERSIONS, NVersionParams, NVersionPolicy, NVersionReport, NVersionSet, VersionBody,
    run_n_version,
};
pub use paths::{
    confining_parent_of, default_self_heal_path_roots, is_filesystem_root,
    reject_world_writable_ancestor_chain, reject_world_writable_dir, require_absolute_root,
    require_absolute_roots, require_confining_root, require_confining_roots,
};
pub use pool::StaticPool;
pub use protected::{
    EntryCallParams, MAX_ENTRY_WAIT_ITERS, ProtectedObject, ProtectedObjectParams, TimedEntryParams,
};
pub use quantified::{MAX_QUANTIFIED_LEN, QuantifiedParams, exists, for_all};
pub use ravenscar::{
    MAX_RAVENSCAR_TASKS, RavenscarProfile, RavenscarSet, RavenscarSetParams, RavenscarTask,
};
pub use recovery_block::{
    AcceptanceTest, MAX_RECOVERY_ALTERNATES, RecoveryBlock, RecoveryBlockParams,
    RecoveryBlockReport, RecoveryBody, run_recovery_block,
};
pub use self_check::{
    SelfCheckConfig, SelfCheckFinding, SelfCheckReport, clear_self_health_monitors,
    install_self_health_monitors, path_matches_digest, reset_and_self_check, run_self_checks,
    seal_bytes, sweep_self_health,
};
pub use self_heal::{
    ENV_ALLOW_UNRESTRICTED_PATHS, ENV_ALLOWED_PATH_ROOT, ENV_KNOWN_GOOD, ENV_SELF_HEAL_REEXEC,
    SELF_CONFIG_UNIT, SELF_IMAGE_UNIT, SelfHealConfig, SelfHealReport, image_was_restored,
    run_self_heal,
};
pub use strategy::{
    BinaryIntegrity, CheckpointRollback, ContractsRecovery, FaultEvent, HealContext, HealStrategy,
    StrategyOutcome, StrategyRegistry, SubprocessSupervisor,
};
pub use supervised_task::{
    MAX_TASK_RESTARTS, SupervisedTaskParams, SupervisedTaskReport, TaskBody, run_supervised_task,
};
pub use unit::{
    CUnitFn, CUnitRegistration, RegisteredUnit, RustUnitRegistration, UnitFn, UnitId, UnitRegistry,
    discover_units, register_c_unit, register_unit, try_run_as_worker,
};

/// Freestanding ``no_std`` vocabulary shared with flight hosts.
pub use lovelacer_core::{
    CoreFaultKind, CoreRangeI64, CoreRangeI64Params, CoreRangeU64, CoreRangeU64Params,
    CoreStaticPool, CoreSystemMode, is_ada_predefined,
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

/// Environment variable for the worker auth read FD (Unix).
pub const WORKER_AUTH_FD_ENV: &str = "LOVELACER_AUTH_FD";

/// Environment variable for the worker descendant-notify write FD (Unix).
pub const WORKER_NOTIFY_FD_ENV: &str = "LOVELACER_NOTIFY_FD";

/// Maximum Unix IPC fault payload accepted from a worker (1 MiB).
pub const MAX_IPC_FAULT_BYTES: usize = 1_048_576;

/// Environment variable for the worker auth channel (Windows).
///
/// Named pipe path (`\\.\pipe\lovelacer-auth-…`) whose server end holds the
/// auth record. The channel is **not** an inheritable `HANDLE` (avoids
/// concurrent `CreateProcess` stealing the auth pipe).
pub const WORKER_AUTH_HANDLE_ENV: &str = "LOVELACER_AUTH_HANDLE";

/// Magic prefix written by the supervisor on the auth FD / handle (`LVA1`).
pub const WORKER_AUTH_MAGIC: &[u8; 4] = b"LVA1";

/// Supervisor PID field length in the worker auth record (little-endian `u32`).
pub const WORKER_AUTH_PID_LEN: usize = 4;

/// Random token length in the worker auth record.
pub const WORKER_AUTH_TOKEN_LEN: usize = 32;

/// Full auth record size: magic + supervisor pid + token.
pub const WORKER_AUTH_RECORD_LEN: usize =
    WORKER_AUTH_MAGIC.len() + WORKER_AUTH_PID_LEN + WORKER_AUTH_TOKEN_LEN;
