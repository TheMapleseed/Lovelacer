//! System modes (no_std).

/// Operational mode discriminant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum CoreSystemMode {
    /// Full capability.
    #[default]
    Nominal,
    /// Reduced capability.
    Degraded,
    /// Minimum safe configuration.
    Safe,
}

impl CoreSystemMode {
    /// Canonical name.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Nominal => "nominal",
            Self::Degraded => "degraded",
            Self::Safe => "safe",
        }
    }

    /// Severity rank (higher = more restrictive).
    pub const fn rank(self) -> u8 {
        match self {
            Self::Nominal => 0,
            Self::Degraded => 1,
            Self::Safe => 2,
        }
    }
}
