//! F1–F5 assurance coverage.

#[test]
fn f1_workspace_lint_configs_exist() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    assert!(root.join("rustfmt.toml").exists());
    assert!(root.join("clippy.toml").exists());
    let workspace = std::fs::read_to_string(root.join("Cargo.toml")).unwrap();
    assert!(workspace.contains("[workspace.lints.clippy]"));
    assert!(workspace.contains("unwrap_used"));
}

#[test]
fn f2_no_std_core() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let manifest = root.join("crates/lovelacer-core/Cargo.toml");
    assert!(manifest.exists());
    let lib = std::fs::read_to_string(root.join("crates/lovelacer-core/src/lib.rs")).unwrap();
    assert!(lib.contains("#![no_std]"));
    // Exercise the dependency graph: core types must be constructible.
    use lovelacer_core::{
        CoreFaultKind, CoreRangeI64, CoreRangeI64Params, CoreStaticPool, CoreSystemMode,
        is_ada_predefined,
    };
    assert!(is_ada_predefined(CoreFaultKind::ConstraintError));
    assert_eq!(CoreSystemMode::Safe.rank(), 2);
    let range = CoreRangeI64::new(CoreRangeI64Params { min: 0, max: 10 });
    assert!(range.contains(5));
    let mut pool: CoreStaticPool<u32, 4> = CoreStaticPool::new();
    let idx = pool.alloc(7).unwrap();
    assert_eq!(*pool.get(idx).unwrap(), 7);
}

#[test]
fn f3_static_pools() {
    use lovelacer::StaticPool;
    let mut pool: StaticPool<u32, 3> = StaticPool::new();
    let a = pool.alloc(1).unwrap();
    let b = pool.alloc(2).unwrap();
    let c = pool.alloc(3).unwrap();
    assert!(pool.alloc(4).is_err());
    assert_eq!(*pool.get(a).unwrap(), 1);
    assert_eq!(pool.free(b).unwrap(), 2);
    let d = pool.alloc(9).unwrap();
    assert_eq!(d, b);
    assert_eq!(*pool.get(c).unwrap(), 3);
    assert_eq!(*pool.get(d).unwrap(), 9);
}

#[test]
fn f4_formal_subset() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let aorte = root.join("docs/aorte.rst");
    assert!(aorte.exists());
    let body = std::fs::read_to_string(&aorte).unwrap();
    assert!(body.contains("AORTE"));
    assert!(body.contains("lovelacer-core"));
    assert!(root.join("docs/ravenscar.rst").exists());
}

#[test]
fn f5_ci_backlog_report() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let workflow = root.join(".github/workflows/ada_rig.yml");
    assert!(workflow.exists());
    let body = std::fs::read_to_string(&workflow).unwrap();
    assert!(body.contains("ada_rig"));
    assert!(body.contains("stress_rig"));
    assert!(body.contains("clippy"));
}
