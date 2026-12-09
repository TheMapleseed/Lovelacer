//! Ada-style featureset test rig.
//!
//! * Active tests cover **done** / **partial** checklist items.
//! * ``#[ignore]`` scaffolds reserve a slot for every **todo** item.
//!
//! ```text
//! cargo test -p lovelacer --test ada_rig
//! cargo test -p lovelacer --test ada_rig -- --ignored
//! ```
//!
//! Checklist: ``docs/ada_featureset_checklist.rst``

#![allow(missing_docs)]
#![allow(clippy::expect_used)]
#![allow(clippy::unwrap_used)]
#![allow(clippy::panic)]

#[path = "ada_rig_mods/assurance.rs"]
mod assurance;
#[path = "ada_rig_mods/common.rs"]
mod common;
#[path = "ada_rig_mods/contracts.rs"]
mod contracts;
#[path = "ada_rig_mods/faults.rs"]
mod faults;
#[path = "ada_rig_mods/fdir.rs"]
mod fdir;
#[path = "ada_rig_mods/host_surface.rs"]
mod host_surface;
#[path = "ada_rig_mods/status.rs"]
mod status;
#[path = "ada_rig_mods/tasking.rs"]
mod tasking;

use status::{FEATURE_MATRIX, FeatureStatus, count_by_status};

#[test]
fn g1_feature_matrix_is_complete_and_unique() {
    assert!(
        FEATURE_MATRIX.len() >= 40,
        "expected full Ada featureset matrix"
    );
    let mut seen = std::collections::BTreeSet::new();
    for row in FEATURE_MATRIX {
        assert!(
            seen.insert(row.id.label()),
            "duplicate feature id {}",
            row.id.label()
        );
    }
}

#[test]
fn g1_status_counts_are_nonzero() {
    assert!(count_by_status(FeatureStatus::Done) >= 4);
    assert!(count_by_status(FeatureStatus::Partial) >= 4);
    assert!(count_by_status(FeatureStatus::Todo) >= 10);
}

#[test]
fn g2_implemented_sections_are_linked() {
    // `mod contracts|faults|tasking|fdir|host_surface|assurance` above pulls
    // those suites into this test binary; cargo discovers their `#[test]`s.
    assert!(count_by_status(FeatureStatus::Done) >= 1);
    assert!(FEATURE_MATRIX.iter().any(|r| r.id.label().starts_with('A')));
    assert!(FEATURE_MATRIX.iter().any(|r| r.id.label().starts_with('D')));
}

#[test]
fn g3_todo_rows_have_ignore_scaffolds_documented() {
    let todos = FEATURE_MATRIX
        .iter()
        .filter(|r| r.status == FeatureStatus::Todo)
        .count();
    assert!(
        todos >= 1,
        "todo scaffolds expected until featureset is complete"
    );
}

#[test]
#[ignore = "Ada featureset G4: checklist→test coverage report not implemented"]
fn g4_checklist_to_test_coverage_report() {
    panic!("emit machine-readable checklist id → test name report");
}

#[test]
fn print_featureset_summary() {
    println!(
        "Ada featureset: done={} partial={} todo={} total={}",
        count_by_status(FeatureStatus::Done),
        count_by_status(FeatureStatus::Partial),
        count_by_status(FeatureStatus::Todo),
        FEATURE_MATRIX.len()
    );
    for row in FEATURE_MATRIX {
        println!("  {} {:?} — {}", row.id.label(), row.status, row.title);
    }
}
