//! Contract cases — disjoint requirement sets (Ada featureset A7).

use crate::error::{Error, Result};
use crate::fault::Fault;
use crate::fault_history::{RecordFaultParams, record_fault};

/// Maximum cases in one set.
pub const MAX_CONTRACT_CASES: usize = 16;

/// Guard / consequence pair (Ada ``Contract_Cases`` style).
#[derive(Clone, Copy)]
pub struct ContractCase {
    /// Case name (diagnostics).
    pub name: &'static str,
    /// When this returns `Ok(true)`, the consequence must hold.
    pub guard: fn() -> std::result::Result<bool, String>,
    /// Required consequence when the guard holds.
    pub consequence: fn() -> std::result::Result<(), String>,
}

/// Parameters for [`ContractCaseSet::new`].
pub struct ContractCaseSetParams {
    /// Logical name (telemetry).
    pub name: String,
    /// Ordered cases; at most one guard may be true (exclusive).
    pub cases: &'static [ContractCase],
    /// When true, exactly one guard must hold; when false, zero is allowed.
    pub require_case: bool,
}

/// Named set of exclusive contract cases.
#[derive(Clone)]
pub struct ContractCaseSet {
    /// Logical name.
    pub name: String,
    /// Cases.
    pub cases: &'static [ContractCase],
    /// Whether exactly one case must match.
    pub require_case: bool,
}

/// Report from [`eval_contract_cases`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContractCaseReport {
    /// Index of the matched case, if any.
    pub matched_index: Option<u32>,
    /// Matched case name, if any.
    pub matched_name: Option<&'static str>,
}

impl ContractCaseSet {
    /// Build a case set.
    pub fn new(params: ContractCaseSetParams) -> Result<Self> {
        if params.cases.len() > MAX_CONTRACT_CASES {
            return Err(Error::InvalidArgument(format!(
                "at most {MAX_CONTRACT_CASES} contract cases"
            )));
        }
        Ok(Self {
            name: params.name,
            cases: params.cases,
            require_case: params.require_case,
        })
    }
}

/// Evaluate exclusive contract cases.
///
/// * Collects all true guards; more than one → ``Program_Error``.
/// * Matched consequence failure → ``Constraint_Error``.
/// * ``require_case`` with zero matches → ``Program_Error``.
pub fn eval_contract_cases(set: &ContractCaseSet) -> Result<ContractCaseReport> {
    let mut matched: Option<(u32, &'static str)> = None;
    let mut index = 0usize;
    while index < set.cases.len() {
        let Some(case) = set.cases.get(index) else {
            break;
        };
        match (case.guard)() {
            Ok(true) => {
                if matched.is_some() {
                    let fault = Fault::program_error(format!(
                        "contract cases '{}': multiple guards true",
                        set.name
                    ));
                    record_fault(RecordFaultParams {
                        unit: set.name.as_str(),
                        fault: &fault,
                    });
                    return Err(Error::Internal(fault.to_string()));
                }
                matched = Some((index as u32, case.name));
                if let Err(message) = (case.consequence)() {
                    let fault = Fault::constraint_error(format!(
                        "contract cases '{}': case '{}' consequence failed: {message}",
                        set.name, case.name
                    ));
                    record_fault(RecordFaultParams {
                        unit: set.name.as_str(),
                        fault: &fault,
                    });
                    return Err(Error::Internal(fault.to_string()));
                }
            }
            Ok(false) => {}
            Err(message) => {
                let fault = Fault::program_error(format!(
                    "contract cases '{}': guard '{}' errored: {message}",
                    set.name, case.name
                ));
                record_fault(RecordFaultParams {
                    unit: set.name.as_str(),
                    fault: &fault,
                });
                return Err(Error::Internal(fault.to_string()));
            }
        }
        index = index.saturating_add(1);
    }

    if matched.is_none() && set.require_case {
        let fault = Fault::program_error(format!(
            "contract cases '{}': no case matched",
            set.name
        ));
        record_fault(RecordFaultParams {
            unit: set.name.as_str(),
            fault: &fault,
        });
        return Err(Error::Internal(fault.to_string()));
    }

    Ok(ContractCaseReport {
        matched_index: matched.map(|(idx, _)| idx),
        matched_name: matched.map(|(_, name)| name),
    })
}
