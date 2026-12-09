//! B1–B6 active; B7 ignored scaffold.

use lovelacer::{Fault, FaultKind, ScopeGuard};
use std::sync::atomic::{AtomicU32, Ordering};

#[test]
fn b1_generic_fault_model() {
    let fault = Fault::reported("sample");
    assert_eq!(fault.kind, FaultKind::Reported);
    assert!(fault.to_string().contains("sample"));

    let signal = Fault::new(FaultKind::SignalExit(9), "killed");
    assert_eq!(signal.kind, FaultKind::SignalExit(9));

    let hang = Fault::hang("worker wedged");
    assert_eq!(hang.kind, FaultKind::Hang);
    assert_eq!(hang.kind.as_str(), "hang");
}

#[test]
fn b2_constraint_error() {
    let fault = Fault::constraint_error("out of range");
    assert_eq!(fault.kind, FaultKind::ConstraintError);
    assert!(fault.kind.is_ada_predefined());
    assert_eq!(fault.kind.as_str(), "constraint_error");
    assert!(fault.to_string().contains("Constraint_Error"));
}

#[test]
fn b3_program_error() {
    let fault = Fault::program_error("erroneous execution");
    assert_eq!(fault.kind, FaultKind::ProgramError);
    assert!(fault.kind.is_ada_predefined());
    assert_eq!(fault.kind.as_str(), "program_error");
}

#[test]
fn b4_storage_error() {
    let fault = Fault::storage_error("pool exhausted");
    assert_eq!(fault.kind, FaultKind::StorageError);
    assert!(fault.kind.is_ada_predefined());
    assert_eq!(fault.kind.as_str(), "storage_error");
}

#[test]
fn b5_tasking_error() {
    let fault = Fault::tasking_error("rendezvous failed");
    assert_eq!(fault.kind, FaultKind::TaskingError);
    assert!(fault.kind.is_ada_predefined());
    assert_eq!(fault.kind.as_str(), "tasking_error");
}

#[test]
fn b6_structured_handlers() {
    static ORDER: AtomicU32 = AtomicU32::new(0);
    {
        let _outer = ScopeGuard::new(|| {
            ORDER.fetch_add(10, Ordering::SeqCst);
        });
        let _inner = ScopeGuard::new(|| {
            ORDER.fetch_add(1, Ordering::SeqCst);
        });
        // Inner drops first → +1 then +10.
    }
    assert_eq!(ORDER.load(Ordering::SeqCst), 11);

    static SKIPPED: AtomicU32 = AtomicU32::new(0);
    {
        let guard = ScopeGuard::new(|| {
            SKIPPED.store(1, Ordering::SeqCst);
        });
        guard.disarm();
    }
    assert_eq!(SKIPPED.load(Ordering::SeqCst), 0);
}

#[test]
fn b7_controlled_types() {
    use lovelacer::{Controlled, ControlledBox, Result as LovResult};
    use std::sync::atomic::{AtomicU32, Ordering};

    static INIT: AtomicU32 = AtomicU32::new(0);
    static ADJUST: AtomicU32 = AtomicU32::new(0);
    static FINAL: AtomicU32 = AtomicU32::new(0);
    INIT.store(0, Ordering::SeqCst);
    ADJUST.store(0, Ordering::SeqCst);
    FINAL.store(0, Ordering::SeqCst);

    #[derive(Clone)]
    struct Sample {
        value: u32,
    }

    impl Controlled for Sample {
        fn initialize(&mut self) -> LovResult<()> {
            INIT.fetch_add(1, Ordering::SeqCst);
            self.value = self.value.saturating_add(1);
            Ok(())
        }
        fn adjust(&mut self) -> LovResult<()> {
            ADJUST.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
        fn finalize(&mut self) -> LovResult<()> {
            FINAL.fetch_add(1, Ordering::SeqCst);
            Ok(())
        }
    }

    let boxed = ControlledBox::new(Sample { value: 0 }).unwrap();
    assert_eq!(boxed.get().unwrap().value, 1);
    assert_eq!(INIT.load(Ordering::SeqCst), 1);
    let clone = boxed.adjusted_clone().unwrap();
    assert_eq!(ADJUST.load(Ordering::SeqCst), 1);
    clone.finalize_now().unwrap();
    drop(boxed);
    assert_eq!(FINAL.load(Ordering::SeqCst), 2);
}
