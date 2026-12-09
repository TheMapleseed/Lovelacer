//! Constrained subtypes / range predicates (Ada featureset A5).

use crate::fault::Fault;

/// Inclusive integer range used as a constrained subtype.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RangeI64 {
    /// Inclusive lower bound.
    pub min: i64,
    /// Inclusive upper bound.
    pub max: i64,
}

/// Parameters for [`RangeI64::new`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RangeI64Params {
    /// Inclusive lower bound.
    pub min: i64,
    /// Inclusive upper bound.
    pub max: i64,
}

impl RangeI64 {
    /// Build a range. Empty ranges (`min > max`) reject every value.
    pub fn new(params: RangeI64Params) -> Self {
        Self {
            min: params.min,
            max: params.max,
        }
    }

    /// Whether `value` lies in ``[min, max]``.
    pub fn contains(self, value: i64) -> bool {
        value >= self.min && value <= self.max
    }

    /// Check `value`; on failure return [`Fault::constraint_error`].
    pub fn check(self, value: i64) -> Result<i64, Fault> {
        if self.contains(value) {
            Ok(value)
        } else {
            Err(Fault::constraint_error(format!(
                "value {value} outside subtype range [{}, {}]",
                self.min, self.max
            )))
        }
    }
}

/// Inclusive unsigned range used as a constrained subtype.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RangeU64 {
    /// Inclusive lower bound.
    pub min: u64,
    /// Inclusive upper bound.
    pub max: u64,
}

/// Parameters for [`RangeU64::new`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RangeU64Params {
    /// Inclusive lower bound.
    pub min: u64,
    /// Inclusive upper bound.
    pub max: u64,
}

impl RangeU64 {
    /// Build a range. Empty ranges (`min > max`) reject every value.
    pub fn new(params: RangeU64Params) -> Self {
        Self {
            min: params.min,
            max: params.max,
        }
    }

    /// Whether `value` lies in ``[min, max]``.
    pub fn contains(self, value: u64) -> bool {
        value >= self.min && value <= self.max
    }

    /// Check `value`; on failure return [`Fault::constraint_error`].
    pub fn check(self, value: u64) -> Result<u64, Fault> {
        if self.contains(value) {
            Ok(value)
        } else {
            Err(Fault::constraint_error(format!(
                "value {value} outside subtype range [{}, {}]",
                self.min, self.max
            )))
        }
    }
}
