//! Class-wide / interface contracts (Ada featureset A8).

use crate::error::{Error, Result};
use crate::fault::Fault;
use crate::fault_history::{RecordFaultParams, record_fault};
use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};

/// Maximum registered class contracts.
pub const MAX_CLASS_CONTRACTS: usize = 32;

/// Maximum members per class.
pub const MAX_CLASS_MEMBERS: usize = 64;

/// Predicate used for class-wide pre/post/invariant checks.
pub type ClassPredicate = fn() -> std::result::Result<(), String>;

/// Contract that applies to every member of a named class.
#[derive(Clone)]
pub struct ClassContract {
    /// Class / interface name.
    pub class: String,
    /// Checked before a member unit runs.
    pub precondition: Option<ClassPredicate>,
    /// Checked after a member unit succeeds.
    pub postcondition: Option<ClassPredicate>,
    /// Checked after postcondition.
    pub invariant: Option<ClassPredicate>,
}

/// Parameters for [`ClassContract::new`].
pub struct ClassContractParams {
    /// Class name.
    pub class: String,
    /// Optional precondition.
    pub precondition: Option<ClassPredicate>,
    /// Optional postcondition.
    pub postcondition: Option<ClassPredicate>,
    /// Optional invariant.
    pub invariant: Option<ClassPredicate>,
}

impl ClassContract {
    /// Build a class contract.
    pub fn new(params: ClassContractParams) -> Self {
        Self {
            class: params.class,
            precondition: params.precondition,
            postcondition: params.postcondition,
            invariant: params.invariant,
        }
    }
}

#[derive(Default)]
struct ClassMap {
    contracts: HashMap<String, ClassContract>,
    members: HashMap<String, HashSet<String>>,
}

fn class_map() -> &'static Mutex<ClassMap> {
    static MAP: OnceLock<Mutex<ClassMap>> = OnceLock::new();
    MAP.get_or_init(|| Mutex::new(ClassMap::default()))
}

fn lock_map() -> std::sync::MutexGuard<'static, ClassMap> {
    class_map()
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Register (or replace) a class-wide contract.
pub fn register_class_contract(contract: ClassContract) -> Result<()> {
    let mut map = lock_map();
    if !map.contracts.contains_key(&contract.class) && map.contracts.len() >= MAX_CLASS_CONTRACTS {
        return Err(Error::InvalidArgument(format!(
            "at most {MAX_CLASS_CONTRACTS} class contracts"
        )));
    }
    map.contracts.insert(contract.class.clone(), contract);
    Ok(())
}

/// Bind a unit name as a member of `class`.
pub fn bind_unit_to_class(unit: &str, class: &str) -> Result<()> {
    let mut map = lock_map();
    let members = map.members.entry(class.to_string()).or_default();
    if !members.contains(unit) && members.len() >= MAX_CLASS_MEMBERS {
        return Err(Error::InvalidArgument(format!(
            "at most {MAX_CLASS_MEMBERS} members for class '{class}'"
        )));
    }
    members.insert(unit.to_string());
    Ok(())
}

/// Fetch the class contract for `class`, if any.
pub fn get_class_contract(class: &str) -> Option<ClassContract> {
    lock_map().contracts.get(class).cloned()
}

/// Classes that list `unit` as a member.
pub fn classes_for_unit(unit: &str) -> Vec<String> {
    let map = lock_map();
    let mut out = Vec::new();
    for (class, members) in &map.members {
        if members.contains(unit) {
            out.push(class.clone());
        }
    }
    out
}

/// Clear all class contracts and memberships (tests).
pub fn clear_class_contracts() {
    let mut map = lock_map();
    map.contracts.clear();
    map.members.clear();
}

/// Evaluate class-wide contracts for `unit` at `phase`.
pub fn eval_class_contracts(unit: &str, phase: ClassContractPhase) -> Result<()> {
    let classes = classes_for_unit(unit);
    let mut index = 0usize;
    while index < classes.len() {
        let Some(class) = classes.get(index) else {
            break;
        };
        if let Some(contract) = get_class_contract(class) {
            let pred = match phase {
                ClassContractPhase::Pre => contract.precondition,
                ClassContractPhase::Post => contract.postcondition,
                ClassContractPhase::Invariant => contract.invariant,
            };
            if let Some(pred) = pred {
                if let Err(message) = pred() {
                    let fault = Fault::constraint_error(format!(
                        "class '{class}' {phase:?} failed for unit '{unit}': {message}"
                    ));
                    record_fault(RecordFaultParams {
                        unit,
                        fault: &fault,
                    });
                    return Err(Error::Internal(fault.to_string()));
                }
            }
        }
        index = index.saturating_add(1);
    }
    Ok(())
}

/// Which class-contract phase to evaluate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClassContractPhase {
    /// Before the unit body.
    Pre,
    /// After successful unit body.
    Post,
    /// After postcondition.
    Invariant,
}
