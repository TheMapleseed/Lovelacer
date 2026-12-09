//! N-version programming (Ada featureset D6).

use crate::error::{Error, Result};
use crate::fault::Fault;
use crate::fault_history::{RecordFaultParams, record_fault};

/// Maximum parallel versions in one N-version set.
pub const MAX_N_VERSIONS: usize = 8;

/// One version body. Returns an opaque comparable result string on success.
pub type VersionBody = fn() -> std::result::Result<String, String>;

/// How to decide among version outputs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NVersionPolicy {
    /// Strict majority of successful results (ties / no majority → fail).
    #[default]
    Majority,
    /// First successful result wins (ordered by version index).
    FirstSuccess,
    /// All successful results must be identical.
    Unanimous,
}

/// Parameters for [`NVersionSet::new`].
pub struct NVersionParams {
    /// Logical name (telemetry unit).
    pub name: String,
    /// Ordered version bodies.
    pub versions: &'static [VersionBody],
    /// Decision policy.
    pub policy: NVersionPolicy,
}

/// N-version execution set.
#[derive(Clone)]
pub struct NVersionSet {
    /// Logical name.
    pub name: String,
    /// Version bodies.
    pub versions: &'static [VersionBody],
    /// Decision policy.
    pub policy: NVersionPolicy,
}

/// Outcome of [`run_n_version`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NVersionReport {
    /// Chosen result payload.
    pub result: String,
    /// Index of a version that produced the chosen result (lowest index).
    pub chosen_index: u32,
    /// How many versions returned `Ok`.
    pub successes: u32,
    /// How many versions returned `Err`.
    pub failures: u32,
}

impl NVersionSet {
    /// Build an N-version set.
    pub fn new(params: NVersionParams) -> Result<Self> {
        if params.versions.is_empty() {
            return Err(Error::InvalidArgument(
                "n-version set requires at least one version".into(),
            ));
        }
        if params.versions.len() > MAX_N_VERSIONS {
            return Err(Error::InvalidArgument(format!(
                "at most {MAX_N_VERSIONS} n-version bodies"
            )));
        }
        Ok(Self {
            name: params.name,
            versions: params.versions,
            policy: params.policy,
        })
    }
}

/// Run all versions and apply the decision policy.
pub fn run_n_version(set: &NVersionSet) -> Result<NVersionReport> {
    let mut successes: Vec<(u32, String)> = Vec::new();
    let mut failures = 0u32;
    let mut index = 0usize;
    while index < set.versions.len() {
        let Some(body) = set.versions.get(index) else {
            break;
        };
        match body() {
            Ok(value) => successes.push((index as u32, value)),
            Err(message) => {
                failures = failures.saturating_add(1);
                let fault = Fault::reported(format!(
                    "n-version '{}': version {index} failed: {message}",
                    set.name
                ));
                record_fault(RecordFaultParams {
                    unit: set.name.as_str(),
                    fault: &fault,
                });
            }
        }
        index = index.saturating_add(1);
    }

    match set.policy {
        NVersionPolicy::FirstSuccess => {
            let Some((chosen_index, result)) = successes.first().cloned() else {
                return Err(Error::BudgetExhausted {
                    unit: set.name.clone(),
                    detail: "n-version: no successful versions".into(),
                });
            };
            Ok(NVersionReport {
                result,
                chosen_index,
                successes: successes.len() as u32,
                failures,
            })
        }
        NVersionPolicy::Unanimous => {
            let Some((chosen_index, result)) = successes.first().cloned() else {
                return Err(Error::BudgetExhausted {
                    unit: set.name.clone(),
                    detail: "n-version: no successful versions".into(),
                });
            };
            if successes.iter().any(|(_, value)| value != &result) {
                return Err(Error::BudgetExhausted {
                    unit: set.name.clone(),
                    detail: "n-version: unanimous policy disagreement".into(),
                });
            }
            Ok(NVersionReport {
                result,
                chosen_index,
                successes: successes.len() as u32,
                failures,
            })
        }
        NVersionPolicy::Majority => decide_majority(MajorityParams {
            name: &set.name,
            successes: &successes,
            failures,
        }),
    }
}

struct MajorityParams<'a> {
    name: &'a str,
    successes: &'a [(u32, String)],
    failures: u32,
}

fn decide_majority(params: MajorityParams<'_>) -> Result<NVersionReport> {
    if params.successes.is_empty() {
        return Err(Error::BudgetExhausted {
            unit: params.name.to_string(),
            detail: "n-version: no successful versions".into(),
        });
    }

    // Count identical payloads (bounded by MAX_N_VERSIONS).
    let mut best_count = 0u32;
    let mut best_value = params.successes[0].1.clone();
    let mut best_index = params.successes[0].0;
    let mut outer = 0usize;
    while outer < params.successes.len() {
        let Some((_, candidate)) = params.successes.get(outer) else {
            break;
        };
        let mut count = 0u32;
        let mut first_index = u32::MAX;
        let mut inner = 0usize;
        while inner < params.successes.len() {
            let Some((idx, value)) = params.successes.get(inner) else {
                break;
            };
            if value == candidate {
                count = count.saturating_add(1);
                if *idx < first_index {
                    first_index = *idx;
                }
            }
            inner = inner.saturating_add(1);
        }
        if count > best_count || (count == best_count && first_index < best_index) {
            best_count = count;
            best_value = candidate.clone();
            best_index = first_index;
        }
        outer = outer.saturating_add(1);
    }

    let total = params.successes.len() as u32;
    let majority_needed = total.saturating_div(2).saturating_add(1);
    if best_count < majority_needed {
        return Err(Error::BudgetExhausted {
            unit: params.name.to_string(),
            detail: format!("n-version: no majority (best={best_count}/{total})"),
        });
    }

    Ok(NVersionReport {
        result: best_value,
        chosen_index: best_index,
        successes: total,
        failures: params.failures,
    })
}
