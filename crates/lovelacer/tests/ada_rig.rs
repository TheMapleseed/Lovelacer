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

use status::{COVERAGE_MAP, FEATURE_MATRIX, FeatureStatus, count_by_status};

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
    assert_eq!(
        count_by_status(FeatureStatus::Done)
            + count_by_status(FeatureStatus::Partial)
            + count_by_status(FeatureStatus::Todo),
        FEATURE_MATRIX.len()
    );
    assert!(count_by_status(FeatureStatus::Done) >= 4);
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
    for row in FEATURE_MATRIX {
        let link = COVERAGE_MAP
            .iter()
            .find(|link| link.id == row.id)
            .unwrap_or_else(|| panic!("missing coverage link for {}", row.id.label()));
        if row.status == FeatureStatus::Todo {
            assert!(
                link.ignored,
                "{} is Todo but coverage link {} is not ignored",
                row.id.label(),
                link.test_path
            );
        }
        if matches!(row.status, FeatureStatus::Done | FeatureStatus::Partial) {
            assert!(
                !link.ignored,
                "{} is {:?} but coverage link {} is still ignored",
                row.id.label(),
                row.status,
                link.test_path
            );
        }
    }
}

#[test]
fn g4_checklist_to_test_coverage_report() {
    assert_eq!(
        COVERAGE_MAP.len(),
        FEATURE_MATRIX.len(),
        "coverage map must cover every checklist id exactly once"
    );
    let mut seen = std::collections::BTreeSet::new();
    println!("checklist_id\tstatus\tignored\ttest_path");
    for row in FEATURE_MATRIX {
        let link = COVERAGE_MAP
            .iter()
            .find(|link| link.id == row.id)
            .unwrap_or_else(|| panic!("missing coverage for {}", row.id.label()));
        assert!(
            seen.insert(row.id.label()),
            "duplicate coverage for {}",
            row.id.label()
        );
        println!(
            "{}\t{:?}\t{}\t{}",
            row.id.label(),
            row.status,
            link.ignored,
            link.test_path
        );
    }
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
