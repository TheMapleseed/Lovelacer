//! Optional linked C smoke test (skipped when `cc` is unavailable).
#![allow(missing_docs)]

use std::process::Command;

#[test]
fn c_smoke_links_and_runs() {
    let crate_dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let repo = crate_dir.join("../..").canonicalize().expect("repo root");
    let script = repo.join("examples/c_smoke/run.sh");
    if !script.exists() {
        eprintln!("skip: missing {}", script.display());
        return;
    }
    if Command::new("cc").arg("--version").output().is_err() {
        eprintln!("skip: cc not available");
        return;
    }
    let status = Command::new("sh")
        .arg(&script)
        .current_dir(&repo)
        .status()
        .expect("spawn c smoke");
    assert!(status.success(), "c smoke failed: {status}");
}
