//! Lovelacer — Ada-inspired configurable self-healing for Rust and C hosts.
//!
//! Default (no config): isolate each protected unit in a subprocess; on fault,
//! kill the child and restart until the restart budget is exhausted, then abort.

#![forbid(unsafe_op_in_unsafe_fn)]
#![deny(missing_docs)]

mod config;
mod engine;
mod error;
mod fault;
mod strategy;
mod unit;

pub use config::{EngineConfig, StrategyKind, TerminalPolicy, load_kdl, load_kdl_str};
pub use engine::{Engine, EngineBuilder, RunOutcome};
pub use error::{Error, Result};
pub use fault::{Fault, FaultKind};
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
