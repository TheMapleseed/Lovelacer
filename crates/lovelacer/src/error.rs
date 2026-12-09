//! Error types for Lovelacer.

use thiserror::Error;

/// Crate-wide result alias.
pub type Result<T> = std::result::Result<T, Error>;

/// Errors produced by configuration, strategy selection, or supervision.
#[derive(Debug, Error)]
pub enum Error {
    /// I/O failure (config file, process spawn, IPC).
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),

    /// KDL parse or schema error.
    #[error("configuration error: {0}")]
    Config(String),

    /// Requested heal strategy is not available or only stubbed.
    #[error("strategy unavailable: {0}")]
    StrategyUnavailable(String),

    /// Named unit was not found in the registry.
    #[error("unknown unit: {0}")]
    UnknownUnit(String),

    /// Restart budget exhausted under a return-error terminal policy.
    #[error("restart budget exhausted for unit '{unit}': {detail}")]
    BudgetExhausted {
        /// Unit that failed.
        unit: String,
        /// Last fault description.
        detail: String,
    },

    /// Unit degraded (disabled) after budget exhaustion.
    #[error("unit '{unit}' degraded after fault: {detail}")]
    Degraded {
        /// Unit that was degraded.
        unit: String,
        /// Last fault description.
        detail: String,
    },

    /// Invalid argument or misuse of the API.
    #[error("invalid argument: {0}")]
    InvalidArgument(String),

    /// Internal invariant violation.
    #[error("internal error: {0}")]
    Internal(String),
}
