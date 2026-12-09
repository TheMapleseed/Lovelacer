//! Ada-style contract registry: pre/post/invariant + recovery handlers.

use crate::error::{Error, Result};
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

/// Predicate used for preconditions, postconditions, and invariants.
///
/// Returns `Ok(())` when the contract holds.
pub type ContractPredicate = fn() -> std::result::Result<(), String>;

/// Recovery handler invoked after a contract fault before retry.
pub type ContractRecovery = fn() -> std::result::Result<(), String>;

/// Full contract set for one named unit.
#[derive(Clone)]
pub struct UnitContract {
    /// Unit name this contract protects.
    pub unit: String,
    /// Checked before the unit runs.
    pub precondition: Option<ContractPredicate>,
    /// Checked after a successful unit return.
    pub postcondition: Option<ContractPredicate>,
    /// Checked after postcondition (type/state invariant).
    pub invariant: Option<ContractPredicate>,
    /// Optional recovery before the next attempt.
    pub recovery: Option<ContractRecovery>,
}

impl UnitContract {
    /// Start a contract for `unit`.
    pub fn new(unit: impl Into<String>) -> Self {
        Self {
            unit: unit.into(),
            precondition: None,
            postcondition: None,
            invariant: None,
            recovery: None,
        }
    }

    /// Set the precondition predicate.
    pub fn precondition(mut self, pred: ContractPredicate) -> Self {
        self.precondition = Some(pred);
        self
    }

    /// Set the postcondition predicate.
    pub fn postcondition(mut self, pred: ContractPredicate) -> Self {
        self.postcondition = Some(pred);
        self
    }

    /// Set the invariant predicate.
    pub fn invariant(mut self, pred: ContractPredicate) -> Self {
        self.invariant = Some(pred);
        self
    }

    /// Set the recovery handler.
    pub fn recovery(mut self, recovery: ContractRecovery) -> Self {
        self.recovery = Some(recovery);
        self
    }
}

#[derive(Default)]
struct ContractMap {
    by_unit: HashMap<String, UnitContract>,
}

fn contracts() -> &'static Mutex<ContractMap> {
    static MAP: OnceLock<Mutex<ContractMap>> = OnceLock::new();
    MAP.get_or_init(|| Mutex::new(ContractMap::default()))
}

fn lock_map() -> std::sync::MutexGuard<'static, ContractMap> {
    contracts()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Register (or replace) a unit contract.
pub fn register_contract(contract: UnitContract) {
    let name = contract.unit.clone();
    lock_map().by_unit.insert(name, contract);
}

/// Fetch a clone of the contract for `unit`, if any.
pub fn get_contract(unit: &str) -> Option<UnitContract> {
    lock_map().by_unit.get(unit).cloned()
}

/// Clear all contracts (tests).
pub fn clear_contracts() {
    lock_map().by_unit.clear();
}

/// Run a predicate, mapping failure to [`Error`].
pub(crate) fn eval_predicate(label: &str, pred: Option<ContractPredicate>) -> Result<()> {
    let Some(pred) = pred else {
        return Ok(());
    };
    pred()
        .map_err(|message| Error::Internal(format!("reported:contract {label} failed: {message}")))
}
