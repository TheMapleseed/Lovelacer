//! Quantified predicates over sequences (Ada featureset A9).

use crate::fault::Fault;

/// Maximum sequence length accepted by quantified checks.
pub const MAX_QUANTIFIED_LEN: usize = 4096;

/// Parameters for [`for_all`] / [`exists`].
pub struct QuantifiedParams<'a, T, P>
where
    P: Fn(&T) -> bool,
{
    /// Sequence under quantification.
    pub items: &'a [T],
    /// Predicate applied to each element.
    pub pred: P,
}

fn reject_oversized<T>(items: &[T]) -> Result<(), Fault> {
    if items.len() > MAX_QUANTIFIED_LEN {
        return Err(Fault::constraint_error(format!(
            "quantified sequence length {} exceeds {MAX_QUANTIFIED_LEN}",
            items.len()
        )));
    }
    Ok(())
}

/// Ada-style ``(for all X of Items => Pred(X))``.
pub fn for_all<T, P>(params: QuantifiedParams<'_, T, P>) -> Result<(), Fault>
where
    P: Fn(&T) -> bool,
{
    reject_oversized(params.items)?;
    let mut index = 0usize;
    while index < params.items.len() {
        let Some(item) = params.items.get(index) else {
            break;
        };
        if !(params.pred)(item) {
            return Err(Fault::constraint_error(format!(
                "for_all failed at index {index}"
            )));
        }
        index = index.saturating_add(1);
    }
    Ok(())
}

/// Ada-style ``(for some X of Items => Pred(X))``.
pub fn exists<T, P>(params: QuantifiedParams<'_, T, P>) -> Result<(), Fault>
where
    P: Fn(&T) -> bool,
{
    reject_oversized(params.items)?;
    let mut index = 0usize;
    while index < params.items.len() {
        let Some(item) = params.items.get(index) else {
            break;
        };
        if (params.pred)(item) {
            return Ok(());
        }
        index = index.saturating_add(1);
    }
    Err(Fault::constraint_error(
        "exists failed: no element satisfied predicate",
    ))
}
