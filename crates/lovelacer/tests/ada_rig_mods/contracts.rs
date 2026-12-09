//! A1–A5 active coverage; A6–A9 ignored scaffolds.

use lovelacer::{
    Engine, FaultKind, RangeI64, RangeI64Params, RangeU64, RangeU64Params, RunOutcome,
    StrategyKind, TerminalPolicy, UnitContract, clear_contracts, register_contract, register_unit,
};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use crate::common::rig_guard;

#[test]
fn a1_a4_precondition_recovery_path() {
    let _g = rig_guard();
    clear_contracts();
    static READY: AtomicU32 = AtomicU32::new(0);
    READY.store(0, Ordering::SeqCst);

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
    let _g = rig_guard();
    clear_contracts();
    static FLAG: AtomicU32 = AtomicU32::new(0);
    FLAG.store(0, Ordering::SeqCst);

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
fn a5_constrained_subtype_range() {
    let signed = RangeI64::new(RangeI64Params { min: -2, max: 5 });
    assert_eq!(signed.check(0).unwrap(), 0);
    let err = signed.check(9).unwrap_err();
    assert_eq!(err.kind, FaultKind::ConstraintError);

    let unsigned = RangeU64::new(RangeU64Params { min: 1, max: 3 });
    assert!(unsigned.contains(2));
    assert!(!unsigned.contains(0));
    assert_eq!(unsigned.check(3).unwrap(), 3);
    assert_eq!(
        unsigned.check(4).unwrap_err().kind,
        FaultKind::ConstraintError
    );
}

#[test]
fn a6_old_and_result_values() {
    use lovelacer::{
        OldI64Params, OldValues, ResultValue, clear_contract_values, get_old_values,
        get_result_value, set_old_values, set_result_value,
    };

    let _g = rig_guard();
    clear_contract_values();
    let mut old = OldValues::new();
    old.set_i64(OldI64Params {
        name: "x".into(),
        value: 10,
    })
    .unwrap();
    set_old_values("rig_a6", old);
    assert_eq!(get_old_values("rig_a6").unwrap().get_i64("x"), Some(10));

    let mut result = ResultValue::new();
    result.set_i64(42);
    set_result_value("rig_a6", result);
    assert_eq!(get_result_value("rig_a6").unwrap().get_i64(), Some(42));
    // Post-style check: 'Result > 'Old("x")
    let old_x = get_old_values("rig_a6").unwrap().get_i64("x").unwrap();
    let res = get_result_value("rig_a6").unwrap().get_i64().unwrap();
    assert!(res > old_x);
    clear_contract_values();
}

#[test]
fn a7_contract_cases() {
    use lovelacer::{
        ContractCase, ContractCaseSet, ContractCaseSetParams, clear_fault_history,
        eval_contract_cases,
    };
    use std::sync::atomic::{AtomicU32, Ordering};

    let _g = rig_guard();
    clear_fault_history();
    static MODE: AtomicU32 = AtomicU32::new(1);
    MODE.store(1, Ordering::SeqCst);

    fn guard_a() -> Result<bool, String> {
        Ok(MODE.load(Ordering::SeqCst) == 1)
    }
    fn cons_a() -> Result<(), String> {
        Ok(())
    }
    fn guard_b() -> Result<bool, String> {
        Ok(MODE.load(Ordering::SeqCst) == 2)
    }
    fn cons_b() -> Result<(), String> {
        Err("b failed".into())
    }

    static CASES: [ContractCase; 2] = [
        ContractCase {
            name: "mode_one",
            guard: guard_a,
            consequence: cons_a,
        },
        ContractCase {
            name: "mode_two",
            guard: guard_b,
            consequence: cons_b,
        },
    ];

    let set = ContractCaseSet::new(ContractCaseSetParams {
        name: "rig_a7".into(),
        cases: &CASES,
        require_case: true,
    })
    .unwrap();
    let report = eval_contract_cases(&set).unwrap();
    assert_eq!(report.matched_name, Some("mode_one"));

    MODE.store(2, Ordering::SeqCst);
    assert!(eval_contract_cases(&set).is_err());
}

#[test]
fn a8_class_wide_contracts() {
    use lovelacer::{
        ClassContract, ClassContractParams, Engine, StrategyKind, TerminalPolicy,
        bind_unit_to_class, clear_class_contracts, register_class_contract, register_unit,
    };
    use std::sync::atomic::{AtomicU32, Ordering};

    let _g = rig_guard();
    clear_contracts();
    clear_class_contracts();
    static CLASS_PRE: AtomicU32 = AtomicU32::new(0);
    CLASS_PRE.store(0, Ordering::SeqCst);

    fn unit() -> Result<(), String> {
        Ok(())
    }
    fn class_pre() -> Result<(), String> {
        if CLASS_PRE.load(Ordering::SeqCst) == 0 {
            CLASS_PRE.store(1, Ordering::SeqCst);
            Err("class not ready".into())
        } else {
            Ok(())
        }
    }

    register_unit("rig_a8", unit);
    bind_unit_to_class("rig_a8", "Sensor").unwrap();
    register_class_contract(ClassContract::new(ClassContractParams {
        class: "Sensor".into(),
        precondition: Some(class_pre),
        postcondition: None,
        invariant: None,
    }))
    .unwrap();

    let engine = Engine::builder()
        .strategy(StrategyKind::ContractsRecovery)
        .terminal(TerminalPolicy::ReturnError)
        .backoff(Duration::ZERO)
        .restart_budget(3)
        .build()
        .unwrap();
    // First attempt fails class pre; no unit recovery — budget may exhaust unless
    // we only need the class check to fire. Use a unit recovery that also arms class.
    // Class pre self-arms on first fail, so second attempt passes.
    assert_eq!(
        engine.run_unit("rig_a8").unwrap(),
        RunOutcome::Success { restarts: 1 }
    );
    clear_class_contracts();
    clear_contracts();
}

#[test]
fn a9_quantified_predicates() {
    use lovelacer::{FaultKind, QuantifiedParams, exists, for_all};

    let items = [1i64, 2, 3, 4];
    for_all(QuantifiedParams {
        items: &items,
        pred: |n| *n > 0,
    })
    .unwrap();
    let err = for_all(QuantifiedParams {
        items: &items,
        pred: |n| *n < 3,
    })
    .unwrap_err();
    assert_eq!(err.kind, FaultKind::ConstraintError);

    exists(QuantifiedParams {
        items: &items,
        pred: |n| *n == 3,
    })
    .unwrap();
    assert_eq!(
        exists(QuantifiedParams {
            items: &items,
            pred: |n| *n == 99,
        })
        .unwrap_err()
        .kind,
        FaultKind::ConstraintError
    );
}
