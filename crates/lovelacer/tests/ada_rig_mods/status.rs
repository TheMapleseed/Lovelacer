//! Canonical Ada featureset status — keep in sync with
//! `docs/ada_featureset_checklist.rst`.

#![allow(dead_code)]

/// Checklist item identifier (matches checklist ``Ax`` / ``Bx`` labels).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FeatureId {
    A1,
    A2,
    A3,
    A4,
    A5,
    A6,
    A7,
    A8,
    A9,
    B1,
    B2,
    B3,
    B4,
    B5,
    B6,
    B7,
    C1,
    C2,
    C3,
    C4,
    C5,
    C6,
    C7,
    C8,
    C9,
    D1,
    D2,
    D3,
    D4,
    D5,
    D6,
    D7,
    D8,
    D9,
    E1,
    E2,
    E3,
    E4,
    E5,
    F1,
    F2,
    F3,
    F4,
    F5,
    G1,
    G2,
    G3,
    G4,
}

/// Implementation readiness for the rig.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FeatureStatus {
    /// Covered by active (non-ignored) tests.
    Done,
    /// Subset works; active tests cover the subset; gaps remain.
    Partial,
    /// Not implemented; scaffold test is ``#[ignore]``.
    Todo,
}

/// One row of the featureset matrix.
#[derive(Debug, Clone, Copy)]
pub struct FeatureRow {
    /// Checklist id.
    pub id: FeatureId,
    /// Short title.
    pub title: &'static str,
    /// Current status.
    pub status: FeatureStatus,
}

/// Full matrix — every checklist id exactly once.
pub const FEATURE_MATRIX: &[FeatureRow] = &[
    FeatureRow {
        id: FeatureId::A1,
        title: "precondition hooks",
        status: FeatureStatus::Done,
    },
    FeatureRow {
        id: FeatureId::A2,
        title: "postcondition hooks",
        status: FeatureStatus::Done,
    },
    FeatureRow {
        id: FeatureId::A3,
        title: "invariants",
        status: FeatureStatus::Done,
    },
    FeatureRow {
        id: FeatureId::A4,
        title: "recovery handlers",
        status: FeatureStatus::Done,
    },
    FeatureRow {
        id: FeatureId::A5,
        title: "constrained subtypes",
        status: FeatureStatus::Done,
    },
    FeatureRow {
        id: FeatureId::A6,
        title: "Old/Result contract values",
        status: FeatureStatus::Done,
    },
    FeatureRow {
        id: FeatureId::A7,
        title: "contract cases",
        status: FeatureStatus::Done,
    },
    FeatureRow {
        id: FeatureId::A8,
        title: "class-wide contracts",
        status: FeatureStatus::Done,
    },
    FeatureRow {
        id: FeatureId::A9,
        title: "quantified predicates",
        status: FeatureStatus::Done,
    },
    FeatureRow {
        id: FeatureId::B1,
        title: "generic Fault model",
        status: FeatureStatus::Done,
    },
    FeatureRow {
        id: FeatureId::B2,
        title: "Constraint_Error",
        status: FeatureStatus::Done,
    },
    FeatureRow {
        id: FeatureId::B3,
        title: "Program_Error",
        status: FeatureStatus::Done,
    },
    FeatureRow {
        id: FeatureId::B4,
        title: "Storage_Error",
        status: FeatureStatus::Done,
    },
    FeatureRow {
        id: FeatureId::B5,
        title: "Tasking_Error",
        status: FeatureStatus::Done,
    },
    FeatureRow {
        id: FeatureId::B6,
        title: "structured handlers + cleanup",
        status: FeatureStatus::Done,
    },
    FeatureRow {
        id: FeatureId::B7,
        title: "Controlled types",
        status: FeatureStatus::Done,
    },
    FeatureRow {
        id: FeatureId::C1,
        title: "subprocess isolation",
        status: FeatureStatus::Done,
    },
    FeatureRow {
        id: FeatureId::C2,
        title: "restart budget + terminals",
        status: FeatureStatus::Done,
    },
    FeatureRow {
        id: FeatureId::C3,
        title: "restart rate window",
        status: FeatureStatus::Done,
    },
    FeatureRow {
        id: FeatureId::C4,
        title: "in-process supervised tasks",
        status: FeatureStatus::Done,
    },
    FeatureRow {
        id: FeatureId::C5,
        title: "protected objects",
        status: FeatureStatus::Done,
    },
    FeatureRow {
        id: FeatureId::C6,
        title: "abort / ATC",
        status: FeatureStatus::Done,
    },
    FeatureRow {
        id: FeatureId::C7,
        title: "timed entry calls",
        status: FeatureStatus::Done,
    },
    FeatureRow {
        id: FeatureId::C8,
        title: "Ravenscar subset",
        status: FeatureStatus::Done,
    },
    FeatureRow {
        id: FeatureId::C9,
        title: "hang timeout force-kill",
        status: FeatureStatus::Done,
    },
    FeatureRow {
        id: FeatureId::D1,
        title: "kill-and-restart supervisor",
        status: FeatureStatus::Done,
    },
    FeatureRow {
        id: FeatureId::D2,
        title: "checkpoint / rollback",
        status: FeatureStatus::Done,
    },
    FeatureRow {
        id: FeatureId::D3,
        title: "binary integrity restore",
        status: FeatureStatus::Done,
    },
    FeatureRow {
        id: FeatureId::D4,
        title: "self-heal on-disk image/config",
        status: FeatureStatus::Done,
    },
    FeatureRow {
        id: FeatureId::D5,
        title: "recovery blocks",
        status: FeatureStatus::Done,
    },
    FeatureRow {
        id: FeatureId::D6,
        title: "N-version execution",
        status: FeatureStatus::Done,
    },
    FeatureRow {
        id: FeatureId::D7,
        title: "periodic health monitors",
        status: FeatureStatus::Done,
    },
    FeatureRow {
        id: FeatureId::D8,
        title: "fault history / telemetry",
        status: FeatureStatus::Done,
    },
    FeatureRow {
        id: FeatureId::D9,
        title: "mode management",
        status: FeatureStatus::Done,
    },
    FeatureRow {
        id: FeatureId::E1,
        title: "Rust crate API",
        status: FeatureStatus::Done,
    },
    FeatureRow {
        id: FeatureId::E2,
        title: "C ABI + smoke",
        status: FeatureStatus::Done,
    },
    FeatureRow {
        id: FeatureId::E3,
        title: "C ABI extended surface (heal/mode)",
        status: FeatureStatus::Done,
    },
    FeatureRow {
        id: FeatureId::E4,
        title: "KDL configuration",
        status: FeatureStatus::Done,
    },
    FeatureRow {
        id: FeatureId::E5,
        title: "C host example apps",
        status: FeatureStatus::Done,
    },
    FeatureRow {
        id: FeatureId::F1,
        title: "NASA-style host lint floor",
        status: FeatureStatus::Done,
    },
    FeatureRow {
        id: FeatureId::F2,
        title: "no_std lovelacer-core",
        status: FeatureStatus::Done,
    },
    FeatureRow {
        id: FeatureId::F3,
        title: "static resource pools",
        status: FeatureStatus::Done,
    },
    FeatureRow {
        id: FeatureId::F4,
        title: "formal / AORTE story",
        status: FeatureStatus::Done,
    },
    FeatureRow {
        id: FeatureId::F5,
        title: "CI ada_rig + backlog report",
        status: FeatureStatus::Done,
    },
    FeatureRow {
        id: FeatureId::G1,
        title: "rig inventory matrix",
        status: FeatureStatus::Done,
    },
    FeatureRow {
        id: FeatureId::G2,
        title: "implemented suites in ada_rig",
        status: FeatureStatus::Done,
    },
    FeatureRow {
        id: FeatureId::G3,
        title: "ignored scaffolds for todos",
        status: FeatureStatus::Done,
    },
    FeatureRow {
        id: FeatureId::G4,
        title: "checklist→test coverage report",
        status: FeatureStatus::Done,
    },
];

/// Maps checklist ids to their primary ada_rig test path.
#[derive(Debug, Clone, Copy)]
pub struct CoverageLink {
    /// Checklist id.
    pub id: FeatureId,
    /// Rust test path inside the ``ada_rig`` binary.
    pub test_path: &'static str,
    /// Whether the linked test is still ``#[ignore]``.
    pub ignored: bool,
}

/// Checklist id → primary test coverage map (G3/G4).
pub const COVERAGE_MAP: &[CoverageLink] = &[
    CoverageLink {
        id: FeatureId::A1,
        test_path: "contracts::a1_a4_precondition_recovery_path",
        ignored: false,
    },
    CoverageLink {
        id: FeatureId::A2,
        test_path: "contracts::a2_a3_postcondition_and_invariant",
        ignored: false,
    },
    CoverageLink {
        id: FeatureId::A3,
        test_path: "contracts::a2_a3_postcondition_and_invariant",
        ignored: false,
    },
    CoverageLink {
        id: FeatureId::A4,
        test_path: "contracts::a1_a4_precondition_recovery_path",
        ignored: false,
    },
    CoverageLink {
        id: FeatureId::A5,
        test_path: "contracts::a5_constrained_subtype_range",
        ignored: false,
    },
    CoverageLink {
        id: FeatureId::A6,
        test_path: "contracts::a6_old_and_result_values",
        ignored: false,
    },
    CoverageLink {
        id: FeatureId::A7,
        test_path: "contracts::a7_contract_cases",
        ignored: false,
    },
    CoverageLink {
        id: FeatureId::A8,
        test_path: "contracts::a8_class_wide_contracts",
        ignored: false,
    },
    CoverageLink {
        id: FeatureId::A9,
        test_path: "contracts::a9_quantified_predicates",
        ignored: false,
    },
    CoverageLink {
        id: FeatureId::B1,
        test_path: "faults::b1_generic_fault_model",
        ignored: false,
    },
    CoverageLink {
        id: FeatureId::B2,
        test_path: "faults::b2_constraint_error",
        ignored: false,
    },
    CoverageLink {
        id: FeatureId::B3,
        test_path: "faults::b3_program_error",
        ignored: false,
    },
    CoverageLink {
        id: FeatureId::B4,
        test_path: "faults::b4_storage_error",
        ignored: false,
    },
    CoverageLink {
        id: FeatureId::B5,
        test_path: "faults::b5_tasking_error",
        ignored: false,
    },
    CoverageLink {
        id: FeatureId::B6,
        test_path: "faults::b6_structured_handlers",
        ignored: false,
    },
    CoverageLink {
        id: FeatureId::B7,
        test_path: "faults::b7_controlled_types",
        ignored: false,
    },
    CoverageLink {
        id: FeatureId::C1,
        test_path: "tasking::c1_c2_subprocess_in_process_restart_budget",
        ignored: false,
    },
    CoverageLink {
        id: FeatureId::C2,
        test_path: "tasking::c1_c2_subprocess_in_process_restart_budget",
        ignored: false,
    },
    CoverageLink {
        id: FeatureId::C3,
        test_path: "tasking::c3_restart_window_rate_limit",
        ignored: false,
    },
    CoverageLink {
        id: FeatureId::C4,
        test_path: "tasking::c4_in_process_supervised_tasks",
        ignored: false,
    },
    CoverageLink {
        id: FeatureId::C5,
        test_path: "tasking::c5_protected_objects",
        ignored: false,
    },
    CoverageLink {
        id: FeatureId::C6,
        test_path: "tasking::c6_abort_atc",
        ignored: false,
    },
    CoverageLink {
        id: FeatureId::C7,
        test_path: "tasking::c7_timed_entry_calls",
        ignored: false,
    },
    CoverageLink {
        id: FeatureId::C8,
        test_path: "tasking::c8_ravenscar_subset",
        ignored: false,
    },
    CoverageLink {
        id: FeatureId::C9,
        test_path: "tasking::c9_hang_timeout_force_kill",
        ignored: false,
    },
    CoverageLink {
        id: FeatureId::D1,
        test_path: "fdir::d1_kill_restart_in_process",
        ignored: false,
    },
    CoverageLink {
        id: FeatureId::D2,
        test_path: "fdir::d2_checkpoint_rollback",
        ignored: false,
    },
    CoverageLink {
        id: FeatureId::D3,
        test_path: "fdir::d3_binary_integrity",
        ignored: false,
    },
    CoverageLink {
        id: FeatureId::D4,
        test_path: "fdir::d4_self_heal_image",
        ignored: false,
    },
    CoverageLink {
        id: FeatureId::D5,
        test_path: "fdir::d5_recovery_blocks",
        ignored: false,
    },
    CoverageLink {
        id: FeatureId::D6,
        test_path: "fdir::d6_n_version",
        ignored: false,
    },
    CoverageLink {
        id: FeatureId::D7,
        test_path: "fdir::d7_health_monitors",
        ignored: false,
    },
    CoverageLink {
        id: FeatureId::D8,
        test_path: "fdir::d8_fault_history",
        ignored: false,
    },
    CoverageLink {
        id: FeatureId::D9,
        test_path: "fdir::d9_mode_management",
        ignored: false,
    },
    CoverageLink {
        id: FeatureId::E1,
        test_path: "host_surface::e1_rust_builder_api",
        ignored: false,
    },
    CoverageLink {
        id: FeatureId::E2,
        test_path: "host_surface::e2_c_header_present",
        ignored: false,
    },
    CoverageLink {
        id: FeatureId::E3,
        test_path: "host_surface::e3_c_abi_extended_surface",
        ignored: false,
    },
    CoverageLink {
        id: FeatureId::E4,
        test_path: "host_surface::e4_kdl_config_parse",
        ignored: false,
    },
    CoverageLink {
        id: FeatureId::E5,
        test_path: "host_surface::e5_c_host_examples",
        ignored: false,
    },
    CoverageLink {
        id: FeatureId::F1,
        test_path: "assurance::f1_workspace_lint_configs_exist",
        ignored: false,
    },
    CoverageLink {
        id: FeatureId::F2,
        test_path: "assurance::f2_no_std_core",
        ignored: false,
    },
    CoverageLink {
        id: FeatureId::F3,
        test_path: "assurance::f3_static_pools",
        ignored: false,
    },
    CoverageLink {
        id: FeatureId::F4,
        test_path: "assurance::f4_formal_subset",
        ignored: false,
    },
    CoverageLink {
        id: FeatureId::F5,
        test_path: "assurance::f5_ci_backlog_report",
        ignored: false,
    },
    CoverageLink {
        id: FeatureId::G1,
        test_path: "g1_feature_matrix_is_complete_and_unique",
        ignored: false,
    },
    CoverageLink {
        id: FeatureId::G2,
        test_path: "g2_implemented_sections_are_linked",
        ignored: false,
    },
    CoverageLink {
        id: FeatureId::G3,
        test_path: "g3_todo_rows_have_ignore_scaffolds_documented",
        ignored: false,
    },
    CoverageLink {
        id: FeatureId::G4,
        test_path: "g4_checklist_to_test_coverage_report",
        ignored: false,
    },
];

impl FeatureId {
    /// Checklist label string (e.g. ``"A1"``).
    pub fn label(self) -> &'static str {
        match self {
            Self::A1 => "A1",
            Self::A2 => "A2",
            Self::A3 => "A3",
            Self::A4 => "A4",
            Self::A5 => "A5",
            Self::A6 => "A6",
            Self::A7 => "A7",
            Self::A8 => "A8",
            Self::A9 => "A9",
            Self::B1 => "B1",
            Self::B2 => "B2",
            Self::B3 => "B3",
            Self::B4 => "B4",
            Self::B5 => "B5",
            Self::B6 => "B6",
            Self::B7 => "B7",
            Self::C1 => "C1",
            Self::C2 => "C2",
            Self::C3 => "C3",
            Self::C4 => "C4",
            Self::C5 => "C5",
            Self::C6 => "C6",
            Self::C7 => "C7",
            Self::C8 => "C8",
            Self::C9 => "C9",
            Self::D1 => "D1",
            Self::D2 => "D2",
            Self::D3 => "D3",
            Self::D4 => "D4",
            Self::D5 => "D5",
            Self::D6 => "D6",
            Self::D7 => "D7",
            Self::D8 => "D8",
            Self::D9 => "D9",
            Self::E1 => "E1",
            Self::E2 => "E2",
            Self::E3 => "E3",
            Self::E4 => "E4",
            Self::E5 => "E5",
            Self::F1 => "F1",
            Self::F2 => "F2",
            Self::F3 => "F3",
            Self::F4 => "F4",
            Self::F5 => "F5",
            Self::G1 => "G1",
            Self::G2 => "G2",
            Self::G3 => "G3",
            Self::G4 => "G4",
        }
    }
}

/// Count rows by status.
pub fn count_by_status(status: FeatureStatus) -> usize {
    FEATURE_MATRIX
        .iter()
        .filter(|row| row.status == status)
        .count()
}
