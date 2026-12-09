//! Constrained ranges (no_std).

/// Inclusive ``i64`` range parameters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CoreRangeI64Params {
    /// Inclusive lower bound.
    pub min: i64,
    /// Inclusive upper bound.
    pub max: i64,
}

/// Inclusive ``i64`` range.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CoreRangeI64 {
    /// Inclusive lower bound.
    pub min: i64,
    /// Inclusive upper bound.
    pub max: i64,
}

impl CoreRangeI64 {
    /// Build from params.
    pub const fn new(params: CoreRangeI64Params) -> Self {
        Self {
            min: params.min,
            max: params.max,
        }
    }

    /// Membership test.
    pub const fn contains(self, value: i64) -> bool {
        value >= self.min && value <= self.max
    }
}

/// Inclusive ``u64`` range parameters.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CoreRangeU64Params {
    /// Inclusive lower bound.
    pub min: u64,
    /// Inclusive upper bound.
    pub max: u64,
}

/// Inclusive ``u64`` range.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CoreRangeU64 {
    /// Inclusive lower bound.
    pub min: u64,
    /// Inclusive upper bound.
    pub max: u64,
}

impl CoreRangeU64 {
    /// Build from params.
    pub const fn new(params: CoreRangeU64Params) -> Self {
        Self {
            min: params.min,
            max: params.max,
        }
    }

    /// Membership test.
    pub const fn contains(self, value: u64) -> bool {
        value >= self.min && value <= self.max
    }
}
