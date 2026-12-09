//! A1–A4 active coverage; A5–A9 ignored scaffolds.

use lovelacer::{
    Engine, RunOutcome, StrategyKind, TerminalPolicy, UnitContract, clear_contracts,
    register_contract, register_unit,
};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

#[test]
fn a1_a4_precondition_recovery_path() {
    clear_contracts();
    static READY: AtomicU32 = AtomicU32::new(0);

    fn unit() -> Result<(), String> {
        Ok(())
    }
    fn pre() -> Result<(), String> {
        if READY.load(Ordering::SeqCst) == 0 {
            Err("not ready".into())
        } else {
            Ok(())
        }
    }
    fn recover() -> Result<(), String> {
        READY.store(1, Ordering::SeqCst);
        Ok(())
    }

    register_unit("rig_contract", unit);
    register_contract(
        UnitContract::new("rig_contract")
            .precondition(pre)
            .recovery(recover),
    );

    let engine = Engine::builder()
        .strategy(StrategyKind::ContractsRecovery)
        .terminal(TerminalPolicy::ReturnError)
        .backoff(Duration::ZERO)
        .restart_budget(3)
        .build()
        .unwrap();

    assert_eq!(
        engine.run_unit("rig_contract").unwrap(),
        RunOutcome::Success { restarts: 1 }
    );
    clear_contracts();
}

#[test]
fn a2_a3_postcondition_and_invariant() {
    clear_contracts();
    static FLAG: AtomicU32 = AtomicU32::new(0);

    fn unit() -> Result<(), String> {
        FLAG.store(1, Ordering::SeqCst);
        Ok(())
    }
    fn post() -> Result<(), String> {
        if FLAG.load(Ordering::SeqCst) == 1 {
            Ok(())
        } else {
            Err("post".into())
        }
    }
    fn inv() -> Result<(), String> {
        Ok(())
    }

    register_unit("rig_post", unit);
    register_contract(
        UnitContract::new("rig_post")
            .postcondition(post)
            .invariant(inv),
    );

    let engine = Engine::builder()
        .strategy(StrategyKind::ContractsRecovery)
        .terminal(TerminalPolicy::ReturnError)
        .backoff(Duration::ZERO)
        .build()
        .unwrap();

    assert_eq!(
        engine.run_unit("rig_post").unwrap(),
        RunOutcome::Success { restarts: 0 }
    );
    clear_contracts();
}

#[test]
#[ignore = "Ada featureset A5: constrained subtypes not implemented"]
fn a5_constrained_subtype_range() {
    panic!("implement constrained subtype range checks");
}

#[test]
#[ignore = "Ada featureset A6: 'Old / 'Result contract values not implemented"]
fn a6_old_and_result_values() {
    panic!("implement Old/Result contract values");
}

#[test]
#[ignore = "Ada featureset A7: contract cases not implemented"]
fn a7_contract_cases() {
    panic!("implement contract cases");
}

#[test]
#[ignore = "Ada featureset A8: class-wide contracts not implemented"]
fn a8_class_wide_contracts() {
    panic!("implement class-wide contracts");
}

#[test]
#[ignore = "Ada featureset A9: quantified predicates not implemented"]
fn a9_quantified_predicates() {
    panic!("implement quantified predicates");
}
