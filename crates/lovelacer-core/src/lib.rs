//! ``no_std`` core of Lovelacer (Ada featureset F2).
//!
//! Freestanding types shared with the host crate's design language: fault
//! kinds, constrained ranges, system modes, and static pools. The host
//! supervisor (`lovelacer`) remains ``std`` by design.

#![no_std]
#![forbid(unsafe_op_in_unsafe_fn)]
#![deny(missing_docs)]

mod fault;
mod mode;
mod pool;
mod range;

pub use fault::{CoreFaultKind, is_ada_predefined};
pub use mode::CoreSystemMode;
pub use pool::CoreStaticPool;
pub use range::{CoreRangeI64, CoreRangeI64Params, CoreRangeU64, CoreRangeU64Params};
