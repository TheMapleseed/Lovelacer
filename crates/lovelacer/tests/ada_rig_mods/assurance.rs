//! F1 partial active; F2–F5 ignored scaffolds.

#[test]
fn f1_workspace_lint_artifacts_exist() {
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
#[ignore = "Ada featureset F5: CI ada_rig backlog report not implemented"]
fn f5_ci_backlog_report() {
    panic!("wire CI matrix for ada_rig + ignored backlog report");
}
