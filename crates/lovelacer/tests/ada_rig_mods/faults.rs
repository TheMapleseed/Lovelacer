//! B1 active; B2–B7 ignored scaffolds.

use lovelacer::{Fault, FaultKind};

#[test]
fn b1_generic_fault_model() {
    let fault = Fault::reported("sample");
    assert_eq!(fault.kind, FaultKind::Reported);
    assert!(fault.to_string().contains("sample"));

    let signal = Fault::new(FaultKind::SignalExit(9), "killed");
    assert_eq!(signal.kind, FaultKind::SignalExit(9));
}

#[test]
#[ignore = "Ada featureset B2: Constraint_Error taxonomy not implemented"]
fn b2_constraint_error() {
    panic!("implement Constraint_Error");
}

#[test]
#[ignore = "Ada featureset B3: Program_Error taxonomy not implemented"]
fn b3_program_error() {
    panic!("implement Program_Error");
}

#[test]
#[ignore = "Ada featureset B4: Storage_Error taxonomy not implemented"]
fn b4_storage_error() {
    panic!("implement Storage_Error");
}

#[test]
#[ignore = "Ada featureset B5: Tasking_Error taxonomy not implemented"]
fn b5_tasking_error() {
    panic!("implement Tasking_Error");
}

#[test]
#[ignore = "Ada featureset B6: structured handlers + cleanup not implemented"]
fn b6_structured_handlers() {
    panic!("implement structured handlers with Finalize ordering");
}

#[test]
#[ignore = "Ada featureset B7: Controlled types not implemented"]
fn b7_controlled_types() {
    panic!("implement Initialize/Adjust/Finalize");
}
