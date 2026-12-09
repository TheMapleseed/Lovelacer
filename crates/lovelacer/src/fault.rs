//! Fault classification for heal decisions (Ada predefined exceptions + host faults).

use std::fmt;

/// Kind of fault observed by a strategy or host check.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FaultKind {
    /// Explicit fault reported by the unit (contract failure, soft error).
    Reported,
    /// Child process exited with a non-zero status.
    NonZeroExit(i32),
    /// Child process terminated by a signal (Unix) or equivalent abrupt death.
    SignalExit(i32),
    /// Child process died without a clean status (kill races, unknown).
    UnexpectedDeath,
    /// Worker exceeded the hang timeout and was force-killed by the supervisor.
    Hang,
    /// Panic caught in-process (contracts / non-subprocess paths).
    Panic,
    /// Checkpoint restore or integrity check failed.
    RecoveryFailed,
    /// Ada ``Constraint_Error`` — range / discriminant / subtype violation.
    ConstraintError,
    /// Ada ``Program_Error`` — erroneous execution / misuse of language rules.
    ProgramError,
    /// Ada ``Storage_Error`` — allocation / stack / storage exhaustion.
    StorageError,
    /// Ada ``Tasking_Error`` — task communication / activation failure.
    TaskingError,
}

impl FaultKind {
    /// Whether this kind maps to an Ada predefined exception class.
    pub fn is_ada_predefined(self) -> bool {
        matches!(
            self,
            Self::ConstraintError | Self::ProgramError | Self::StorageError | Self::TaskingError
        )
    }

    /// Stable short name for telemetry / KDL / C ABI surfaces.
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Reported => "reported",
            Self::NonZeroExit(_) => "non_zero_exit",
            Self::SignalExit(_) => "signal_exit",
            Self::UnexpectedDeath => "unexpected_death",
            Self::Hang => "hang",
            Self::Panic => "panic",
            Self::RecoveryFailed => "recovery_failed",
            Self::ConstraintError => "constraint_error",
            Self::ProgramError => "program_error",
            Self::StorageError => "storage_error",
            Self::TaskingError => "tasking_error",
        }
    }
}

impl fmt::Display for FaultKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Reported => write!(f, "reported"),
            Self::NonZeroExit(code) => write!(f, "non-zero exit ({code})"),
            Self::SignalExit(sig) => write!(f, "signal exit ({sig})"),
            Self::UnexpectedDeath => write!(f, "unexpected death"),
            Self::Hang => write!(f, "hang"),
            Self::Panic => write!(f, "panic"),
            Self::RecoveryFailed => write!(f, "recovery failed"),
            Self::ConstraintError => write!(f, "Constraint_Error"),
            Self::ProgramError => write!(f, "Program_Error"),
            Self::StorageError => write!(f, "Storage_Error"),
            Self::TaskingError => write!(f, "Tasking_Error"),
        }
    }
}

/// A concrete fault instance attached to a heal context.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fault {
    /// Classification.
    pub kind: FaultKind,
    /// Human-readable detail (never assume it is safe for untrusted display surfaces).
    pub message: String,
}

impl Fault {
    /// Create a fault with the given kind and message.
    pub fn new(kind: FaultKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }

    /// Explicit unit-reported fault.
    pub fn reported(message: impl Into<String>) -> Self {
        Self::new(FaultKind::Reported, message)
    }

    /// Ada ``Constraint_Error``.
    pub fn constraint_error(message: impl Into<String>) -> Self {
        Self::new(FaultKind::ConstraintError, message)
    }

    /// Ada ``Program_Error``.
    pub fn program_error(message: impl Into<String>) -> Self {
        Self::new(FaultKind::ProgramError, message)
    }

    /// Ada ``Storage_Error``.
    pub fn storage_error(message: impl Into<String>) -> Self {
        Self::new(FaultKind::StorageError, message)
    }

    /// Ada ``Tasking_Error``.
    pub fn tasking_error(message: impl Into<String>) -> Self {
        Self::new(FaultKind::TaskingError, message)
    }

    /// Worker hang (supervisor timeout + forced kill).
    pub fn hang(message: impl Into<String>) -> Self {
        Self::new(FaultKind::Hang, message)
    }
}

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.kind, self.message)
    }
}
