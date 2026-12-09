//! Lovelacer — Ada-inspired configurable self-healing for Rust and C hosts.
//!
//! Default (no config): isolate each protected unit in a subprocess; on fault,
//! kill the child and restart until the restart budget is exhausted, then abort.

#![forbid(unsafe_op_in_unsafe_fn)]
#![deny(missing_docs)]

mod checkpoint_registry;
mod config;
mod contract_registry;
mod engine;
mod error;
mod fault;
mod integrity;
mod self_heal;
mod strategy;
mod unit;

pub use checkpoint_registry::{
    CheckpointHooks, CheckpointHooksParams, RestoreFn, SnapshotFn, clear_checkpoints,
    register_checkpoint_hooks, restore_checkpoint, take_checkpoint,
};
pub use config::{EngineConfig, StrategyKind, TerminalPolicy, load_kdl, load_kdl_str};
pub use contract_registry::{
    ContractPredicate, ContractRecovery, UnitContract, clear_contracts, get_contract,
    register_contract,
};
pub use engine::{Engine, EngineBuilder, RestartWindowParams, RunOutcome, UnitRunResult};
pub use error::{Error, Result};
pub use fault::{Fault, FaultKind};
pub use integrity::{
    IntegrityPolicy, MAX_INTEGRITY_BYTES, clear_integrity_policy, clear_restore_flag, digest_file,
    fnv1a64, get_integrity_policy, last_restore_occurred, prepare_digest, restore_from_known_good,
    set_integrity_policy, verify_artifact,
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
