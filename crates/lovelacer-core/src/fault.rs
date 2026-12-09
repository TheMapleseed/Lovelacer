//! Fault kind taxonomy (no_std).

/// Kind discriminant mirrored by host [`lovelacer::FaultKind`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CoreFaultKind {
    /// Explicit reported fault.
    Reported,
    /// Non-zero process exit.
    NonZeroExit,
    /// Signal / abrupt death.
    SignalExit,
    /// Unexpected death.
    UnexpectedDeath,
    /// Supervisor hang timeout / forced kill.
    Hang,
    /// Panic.
    Panic,
    /// Recovery failed.
    RecoveryFailed,
    /// Ada ``Constraint_Error``.
    ConstraintError,
    /// Ada ``Program_Error``.
    ProgramError,
    /// Ada ``Storage_Error``.
    StorageError,
    /// Ada ``Tasking_Error``.
    TaskingError,
}

impl CoreFaultKind {
    /// Stable name.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Reported => "reported",
            Self::NonZeroExit => "non_zero_exit",
            Self::SignalExit => "signal_exit",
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

/// Whether this kind is an Ada predefined exception class.
pub const fn is_ada_predefined(kind: CoreFaultKind) -> bool {
    matches!(
        kind,
        CoreFaultKind::ConstraintError
            | CoreFaultKind::ProgramError
            | CoreFaultKind::StorageError
            | CoreFaultKind::TaskingError
    )
}
