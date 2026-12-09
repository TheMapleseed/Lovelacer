//! Fault classification for heal decisions.

use std::fmt;

/// Kind of fault observed by a strategy.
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
    /// Panic caught in-process (contracts / non-subprocess paths).
    Panic,
    /// Checkpoint restore or integrity check failed.
    RecoveryFailed,
}

impl fmt::Display for FaultKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Reported => write!(f, "reported"),
            Self::NonZeroExit(code) => write!(f, "non-zero exit ({code})"),
            Self::SignalExit(sig) => write!(f, "signal exit ({sig})"),
            Self::UnexpectedDeath => write!(f, "unexpected death"),
            Self::Panic => write!(f, "panic"),
            Self::RecoveryFailed => write!(f, "recovery failed"),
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
}

impl fmt::Display for Fault {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.kind, self.message)
    }
}
