//! F1/F5 active; F2–F4 ignored scaffolds.

#[test]
fn f1_workspace_lint_configs_exist() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    assert!(root.join("rustfmt.toml").exists());
    assert!(root.join("clippy.toml").exists());
}

#[test]
#[ignore = "Ada featureset F2: no_std lovelacer-core not implemented"]
fn f2_no_std_core() {
    panic!("implement lovelacer-core no_std");
}

#[test]
#[ignore = "Ada featureset F3: static resource pools not implemented"]
fn f3_static_pools() {
    panic!("implement static resource pools");
}

#[test]
#[ignore = "Ada featureset F4: formal / AORTE story not implemented"]
fn f4_formal_subset() {
    panic!("implement formal / AORTE assurance story");
}

#[test]
fn f5_ci_backlog_report() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let workflow = root.join(".github/workflows/ada_rig.yml");
    assert!(
        workflow.exists(),
        "expected .github/workflows/ada_rig.yml for CI ada_rig"
    );
    let body = std::fs::read_to_string(&workflow).expect("read ada_rig workflow");
    assert!(body.contains("ada_rig"));
    assert!(body.contains("print_featureset_summary") || body.contains("g4_checklist"));
}
